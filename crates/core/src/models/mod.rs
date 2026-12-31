//! Live harness model lists, table rendering, selection and score persistence.

mod lookup;
mod render;
mod scores;

use std::future::Future;

use crate::{
    core::Core,
    error::CoreError,
    harness::Harness,
    protocol::{Empty, HarnessModels, ModelRow, ModelsTableResult, methods},
    registry::Registry,
    usage,
};

pub(crate) use lookup::hermes as lookup_hermes;
pub use lookup::{ListedModel, lookup, validate_selection};
pub use render::render_table;
pub use scores::{ModelScores, read_scores, set, tier_name};

pub fn register(r: &mut Registry) {
    r.handle::<methods::ModelsTable, _, _>(|ctx, params| async move {
        Ok(table(&ctx.core, &params.harnesses).await)
    });
    r.handle::<methods::ModelsSet, _, _>(|ctx, params| async move {
        set(&ctx.core, params).await?;
        Ok(Empty {})
    });
}

/// Runs model lookups in parallel and combines their ordered results with the
/// shared usage cache and the local score table.
pub async fn table(core: &Core, harnesses: &[Harness]) -> ModelsTableResult {
    table_with(core, harnesses, |harness, core| async move {
        lookup(harness, &core).await
    })
    .await
}

/// `table`의 본체. 하니스별 조회를 `find`로 받는다(시험이 가짜 조회를 건다).
async fn table_with<F, Fut>(core: &Core, harnesses: &[Harness], find: F) -> ModelsTableResult
where
    F: Fn(Harness, Core) -> Fut,
    Fut: Future<Output = Result<Vec<ListedModel>, CoreError>> + Send + 'static,
{
    let harnesses = if harnesses.is_empty() {
        &Harness::ALL
    } else {
        harnesses
    };
    let mut tasks = tokio::task::JoinSet::new();
    let mut order = Vec::new();
    for &harness in harnesses {
        order.push(tasks.spawn(find(harness, core.clone())).id());
    }
    let file = core.paths().model_scores_json();
    let (usage, scores, mut listed) =
        tokio::join!(usage::for_model_table(core), read_scores(&file), async {
            // JoinSet completes in arbitrary order. Use the task IDs to recover request order.
            let mut results = std::collections::HashMap::new();
            while let Some(result) = tasks.join_next_with_id().await {
                match result {
                    Ok((id, rows)) => {
                        results.insert(id, rows.map_err(|err| err.message));
                    }
                    Err(err) => {
                        results.insert(err.id(), Err("모델 목록 작업이 끝나지 못했다".to_owned()));
                    }
                }
            }
            results
        },);
    let scores_error = scores.as_ref().err().map(|err| err.message.clone());
    let scores = scores.unwrap_or_default();
    let harnesses = order
        .into_iter()
        .zip(harnesses)
        .map(|(id, &harness)| {
            let rows = listed.remove(&id).expect("joined lookup");
            let usage = usage.snapshots.iter().find(|s| s.cli == harness).cloned();
            let (models, error) = match rows {
                Ok(rows) => (
                    rows.into_iter()
                        .map(|row| ModelRow {
                            tier: scores.tier(harness, &row.id),
                            score: scores.score(&row.id),
                            id: row.id,
                            efforts: row.efforts,
                        })
                        .collect(),
                    None,
                ),
                Err(err) => (Vec::new(), Some(err)),
            };
            HarnessModels {
                harness,
                usage,
                models,
                error,
            }
        })
        .collect();
    ModelsTableResult {
        harnesses,
        scores_error,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::paths::{HomeEnv, Paths};
    use crate::registry::Registry;

    // 잡는 결함(spec/02 4.14): 한 하니스의 조회 실패(오류·패닉)가 다른 하니스의 표까지 비우거나 요청 전체를 실패시킨다.
    #[tokio::test]
    async fn one_harness_failing_does_not_spread_to_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(dir.path());
        let core = Core::new(
            home.clone(),
            Paths::new(&home, false),
            "test".into(),
            Default::default(),
            Duration::from_secs(5),
            Registry::new(),
        );
        let result = table_with(&core, &Harness::ALL, |harness, _| async move {
            match harness {
                Harness::Claude => Err(CoreError::failed("형식이 다름")),
                Harness::Codex => Ok(vec![ListedModel {
                    id: "gpt-x".into(),
                    efforts: vec!["high".into()],
                    aliases: vec![],
                }]),
                Harness::Agy => panic!("조회 작업이 죽었다"),
                Harness::Opencode | Harness::Hermes => Ok(vec![]),
            }
        })
        .await;
        let by = |h: Harness| result.harnesses.iter().find(|r| r.harness == h).unwrap();
        assert_eq!(
            result
                .harnesses
                .iter()
                .map(|r| r.harness)
                .collect::<Vec<_>>(),
            Harness::ALL,
            "요청한 순서를 지킨다"
        );
        assert_eq!(by(Harness::Claude).error.as_deref(), Some("형식이 다름"));
        assert!(by(Harness::Claude).models.is_empty());
        assert!(by(Harness::Agy).error.is_some());
        assert!(by(Harness::Agy).models.is_empty());
        let codex = by(Harness::Codex);
        assert!(codex.error.is_none());
        assert_eq!(codex.models.len(), 1);
        assert_eq!(codex.models[0].id, "gpt-x");
    }
}
