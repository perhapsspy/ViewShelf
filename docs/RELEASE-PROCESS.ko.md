# 릴리즈 프로세스

ViewShelf 릴리즈 절차. 2026-12-27 v2.8.6 릴리즈에서 겪은 실패를 기준으로 작성.

## 제약 먼저

- Muse GitHub 앱은 PR 방식만 가능. main 직접 푸시, 바이너리, `.github/workflows/*` 변경은 403으로 차단
- 워크플로 파일 변경과 릴리즈 생성/삭제는 사용자 Chrome(브라우저 작업)으로 처리
- 커넥터 쓰기마다 승인 프롬프트 발생. 쓰기를 몰아서 한 번에 처리하는 것이 원칙

## 단계

### 1. 로컬 준비 (승인 없음)

- 버전 올리기, CHANGELOG 갱신
- 릴리즈 노트 작성: `python scripts/make_release_notes.py vX.Y.Z`로 `docs/releases/vX.Y.Z.md` 생성 후 내용 채우기
  - 형식: 한국어 명사형 개조식, 설명은 정중하게. 영문 병기
  - 이 파일이 릴리즈 본문의 원본. CI가 그대로 사용
- 전체 테스트: `node test/core.test.js && node test/frontend.test.js`
  - 워크플로 YAML 파싱 검사 포함. 들여쓰기 오류는 여기서 잡힘
- 포터블 zip 로컬 빌드와 실기기 확인

### 2. 코드 푸시 (승인 1회 목표)

- 브랜치 생성, 텍스트 파일 전체를 스냅샷 푸시 1회로 전송
- PR 생성 1회
- PR CI는 빠른 test job만 실행. Windows 빌드는 main/태그/수동에서만
- CI 통과 후 squash 머지 1회
- 바이너리 파일(PNG 등)이 바뀌었으면 브라우저 웹 업로드로 같은 브랜치에 추가

### 3. 워크플로 변경 시 (브라우저 1회)

- 로컬 `.github/workflows/build.yml`을 `~/workspace/your_files/viewshelf-build.yml`로 복사해 업로드용으로 준비
- 브라우저 작업으로 파일 전체 교체 커밋. 부분 편집은 들여쓰기 오류의 원인이라 금지
- 커밋 후 Actions 실행이 YAML 오류 없이 시작되는지 확인

### 4. 릴리즈 발행 (브라우저 1회)

- 릴리즈 노트 파일 `docs/releases/vX.Y.Z.md`가 main에 들어간 뒤에 발행
- GitHub 웹 UI에서 태그 `vX.Y.Z` 신규 생성, 대상 main 최신, 제목 `vX.Y.Z`
- 본문은 비워도 됨. 태그 CI가 `docs/releases/vX.Y.Z.md`를 본문으로 사용
- `generate_release_notes`는 false 고정. true면 손으로 쓴 노트를 덮어씀

### 5. 자산 확인

- 태그 CI 완료 후 릴리즈 자산 5개 확인
  - `viewshelf-portable-vX.Y.Z.zip`
  - `viewshelf-plugin-raw.zip`, `viewshelf-plugin-pdf.zip`
  - `viewshelf-plugins.json`, `viewshelf-update.json`
- 자산이 없으면 Actions에서 태그 실행 존재 여부부터 확인

## 실패 복구

| 증상 | 원인 | 복구 |
|---|---|---|
| CI 실행 자체가 없음, Invalid workflow file | 워크플로 YAML 들여쓰기 오류 | 로컬 YAML 검사 후 파일 전체 교체 업로드 |
| 자산이 안 붙음 | 태그가 오류 커밋을 가리킴 | 릴리즈와 태그 삭제 후 main 최신으로 재발행 |
| 릴리즈 노트가 영문 자동 생성으로 바뀜 | `generate_release_notes: true` | false로 수정, 노트는 `docs/releases/` 파일로 관리 |
| 푸시 403 | 워크플로/바이너리/main 직접 푸시 | PR 경로 또는 브라우저 업로드로 전환 |
| 승인 프롬프트 과다 | 쓰기를 잘게 나눔 | 스냅샷 푸시 1회, 브라우저 작업 1회로 묶기 |

## 체크리스트

- [ ] 버전, CHANGELOG, `docs/releases/vX.Y.Z.md`
- [ ] 로컬 테스트 전체 통과 (YAML 검사 포함)
- [ ] 스냅샷 푸시 1회, PR, CI 통과, 머지
- [ ] 워크플로 변경 있으면 전체 교체 업로드와 실행 확인
- [ ] 릴리즈 발행 (태그 신규, main 최신)
- [ ] 자산 5개 확인
- [ ] 앱에서 업데이트 확인과 플러그인 다운로드 동작 확인
