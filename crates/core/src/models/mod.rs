//! Live harness model lists, table rendering, selection and score persistence.

mod lookup;
mod render;
mod scores;

use crate::{
    core::Core,
    harness::Harness,
    protocol::{Empty, HarnessModels, ModelRow, ModelsTableResult, methods},
    registry::Registry,
    usage,
};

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
    let harnesses = if harnesses.is_empty() {
        &Harness::ALL
    } else {
        harnesses
    };
    let mut tasks = tokio::task::JoinSet::new();
    let mut order = Vec::new();
    for &harness in harnesses {
        let version = core.version().to_owned();
        order.push(
            tasks
                .spawn(async move { lookup(harness, &version).await })
                .id(),
        );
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
                            tier: scores.tier(&row.id),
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
