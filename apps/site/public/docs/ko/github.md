# GitHub

풀 리퀘스트 리뷰와 병합, 이슈 확인

## 사전 준비

GitHub CLI 설치와 로그인

```
brew install gh
gh auth login
```

## 풀 리퀘스트

오른쪽 패널에서 **GitHub**를 선택합니다. PR은 리뷰 요청받은 PR, 내가 만든 PR, 열린 PR 전체로 구분됩니다. PR을 선택하면 본문, 검사 결과, 댓글, 변경된 파일이 표시됩니다.

| 버튼 | 동작 |
|---|---|
| Checkout | PR 브랜치로 전환 |
| Comment | 댓글 작성 |
| Review | 댓글, 승인, 변경 요청 |
| Merge pull request | 확인 후 저장소의 기본 방식으로 병합 |

검사가 실패했거나 충돌이 있으면 병합할 수 없습니다.

## 이슈에서 세션 시작

**Issues** 목록의 이슈에 마우스를 올리고 시작 아이콘(Start working on issue)을 클릭하면 새 세션 화면이 열리고 이슈의 번호, 제목, 본문이 입력됩니다.
