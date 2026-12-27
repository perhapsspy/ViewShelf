# 릴리즈 프로세스

ViewShelf 릴리즈 절차. 레포 전용 토큰 커넥터
(`custom.github-viewshelf`) 기준으로 작성.

## 제약 먼저

- 토큰은 `perhapsspy/ViewShelf` 전용, Contents·Actions·Workflows
  읽기/쓰기 권한. main 직접 푸시, 바이너리 파일,
  `.github/workflows/*` 변경, 릴리즈 생성까지 승인 없이 처리 가능
- 헬퍼: `~/workspace/custom-connectors/custom.github-viewshelf/bin/gh.py`
  - 읽기: `gh.py get <api-path>`
  - 파일 1개 푸시: `gh.py put-file <repo-path> <local-file> <message> main`
  - 릴리즈: `gh.py release <tag> <name> <body-file> main`
  - 임의 쓰기: `gh.py post|patch|put <api-path> <json-file>`,
    삭제: `gh.py delete <api-path>`
- 변경 파일이 많으면 Git Data API로 한 커밋에 묶어 푸시
  (blobs → tree → commit → ref update). 파일별 커밋 금지

## 단계

### 1. 로컬 준비

- 버전 올리기: `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`,
  `src-tauri/Cargo.lock`의 viewshelf 패키지 버전. 그 외 표기는
  검색으로 확인
- CHANGELOG 갱신. 미출시 항목을 새 버전 제목으로 확정
- 릴리즈 노트 작성: `docs/releases/vX.Y.Z.md`
  - 형식: 한국어 명사형 개조식, 설명은 정중하게. 영문 병기
  - 이 파일이 릴리즈 본문의 원본. CI도 그대로 사용
- 전체 테스트: `node test/core.test.js && node test/frontend.test.js`
  - 워크플로 YAML 파싱 검사 포함. 들여쓰기 오류는 여기서 잡힘
  - 가능하면 qa `cargo test`도 실행
- 포터블 zip 로컬 빌드: `python3 scripts/release.py`로
  `releases/viewshelf-portable-vX.Y.Z.zip` 생성,
  `~/workspace/your_files/viewshelf-portable.zip`로 복사.
  이전본은 `viewshelf-portable-v<이전>-backup.zip`으로 백업 유지.
  exe 크기 확인

### 2. 코드 푸시 (한 커밋)

- 푸시 전 로컬 트리와 레포 main 차이(diff) 확인.
  의도한 변경만 올라가는지 검증
- `.gitignore` 대상은 제외: `vendor/`, `target/`, `releases/`,
  `*.db`, `*.log`, 생성 아이콘(`src-tauri/icons/icon.ico`,
  `src-tauri/icons/icon.png`, `src/icon.png`), qa 픽스처/캐시 등
- Git Data API로 blobs → tree(base_tree: main 최신) → commit →
  `refs/heads/main` update. 바이너리와 워크플로 파일 포함 가능
- 푸시 후 main 최신 커밋 해시 확인

### 3. 릴리즈 발행

- 릴리즈 노트 파일 `docs/releases/vX.Y.Z.md`가 main에 들어간 뒤에 발행
- `gh.py release vX.Y.Z vX.Y.Z docs/releases/vX.Y.Z.md main`
  (태그 신규 생성, 대상 main 최신, 본문은 노트 파일)
- 태그 CI가 같은 노트 파일을 본문으로 다시 적용하고 자산을 첨부.
  `generate_release_notes`는 false 고정. true면 손으로 쓴 노트를 덮어씀

### 4. 자산 확인

- 태그 CI 완료까지 기다려 릴리즈 자산 5개와 크기 확인
  - `viewshelf-portable-vX.Y.Z.zip`
  - `viewshelf-plugin-raw.zip`, `viewshelf-plugin-pdf.zip`
  - `viewshelf-plugins.json`, `viewshelf-update.json`
- 플러그인 소스나 LibRaw/fetch 스크립트가 바뀌었으면 플러그인
  캐시 키가 달라져 재빌드됨을 CI 로그로 확인
- 자산이 없으면 Actions에서 태그 실행 존재 여부부터 확인

## 실패 복구

| 증상 | 원인 | 복구 |
|---|---|---|
| CI 실행 자체가 없음, Invalid workflow file | 워크플로 YAML 들여쓰기 오류 | 로컬 YAML 검사 후 워크플로 파일 전체 교체 푸시 |
| 자산이 안 붙음 | 태그가 오류 커밋을 가리킴 | 릴리즈와 태그 삭제 후 main 최신으로 재발행 |
| 릴리즈 노트가 영문 자동 생성으로 바뀜 | `generate_release_notes: true` | false로 수정, 노트는 `docs/releases/` 파일로 관리 |
| 푸시 401/403 | 토큰 만료·권한 부족 | 요청 형태 확인 후 커넥터 재연결 |
| 릴리즈 생성 422 | 태그 이미 존재 | 기존 릴리즈 조회 후 재시도 여부 판단 |

## 체크리스트

- [ ] 버전, CHANGELOG, `docs/releases/vX.Y.Z.md`
- [ ] 로컬 테스트 전체 통과 (YAML 검사 포함)
- [ ] 포터블 zip 빌드, 이전본 백업, exe 크기 확인
- [ ] 로컬↔main diff 검증 후 한 커밋 푸시
- [ ] 릴리즈 발행 (태그 신규, main 최신)
- [ ] 태그 CI 완료, 자산 5개와 크기 확인
- [ ] 플러그인 재빌드 여부 확인 (소스 변경 시)
- [ ] 앱에서 업데이트 확인과 플러그인 다운로드 동작 확인
