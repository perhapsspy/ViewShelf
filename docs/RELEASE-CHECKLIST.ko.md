# 릴리즈 전 체크리스트

릴리즈 발행 전후에 최대한 확인하는 절차. 자동 검사는
`python3 scripts/release_check.py` 하나로 돌리고, 나머지는
수동 확인 항목이다. 하나라도 FAIL이면 발행하지 않는다.
이미 발행된 릴리즈에 돌렸을 때 FAIL이 나오면, 그 항목이
실사용 버그인지 테스트 문제인지 구분해서 기록한다.

## 1. 자동 검사 (발행 전 필수)

- [ ] `python3 scripts/release_check.py` 전체 PASS
  - 버전 일치: tauri.conf.json, Cargo.toml, Cargo.lock,
    CHANGELOG 최상단, docs/releases/vX.Y.Z.md 존재
  - 릴리즈 노트 본문에 버전 중복 표기 없음, 한/영 병기
  - JS 전체 문법 검사 (node --check)
  - 테스트 종료 코드 0 **그리고** 기대 로그 전 그룹 출력
    - 종료 코드만 믿지 않는다. async 테스트가 settle 안 되는
      Promise를 기다리면 Node가 조용히 exit 0으로 끝나고
      뒤쪽 그룹이 통째로 안 돌 수 있다 (v2.9.6에서 실제 발생)
  - 로컬 포터블 zip 해시 = update.json, zip 무결성, exe 포함
- [ ] qa 백엔드 테스트: `cargo test --manifest-path qa/Cargo.toml`
  전체 통과, 통과 개수 기록 (개수가 줄면 이유 확인)
- [ ] 다운로드 TLS 설정 회귀 테스트 통과 (qa 테스트에 포함,
  CI test 잡이 qa 전체를 실행하고 release_check가 그 단계와
  app/qa ureq feature 동일성·NativeTls 고정을 검사한다).
  ureq 기본 제공자는 Rustls라, native-tls 빌드에서 제공자·
  루트 인증서를 명시하지 않으면 업데이트/플러그인 HTTPS가
  전부 실패한다 (v2.9.2-v2.9.6에서 실제 발생)
- [ ] 워크플로 YAML 파싱 (프론트 테스트에 포함됨을 확인)

## 2. 변경 범위·회귀 리뷰 (발행 전)

- [ ] 로컬 트리 ↔ main diff 확인. 의도한 파일만 변경
- [ ] 이번 변경이 건드린 경로의 기존 동작 회귀 점검
  - 상태 전이, 취소/복구, 빈 상태, 오류 상태
  - agreed decision이 깨지지 않았는지 (단축키, 클릭 존,
    삭제 흐름, 자동 이동 등)
- [ ] 성능: 큰 폴더/큰 아카이브/느린 매체에서 사용자 동작이
  스캔·썸네일에 막히지 않는지
- [ ] 보안·프라이버시: 로그에 파일명/경로 없음, 아카이브
  경로 탈출·심링크 제외, 플러그인 해시 검증 유지
- [ ] UX: 오버레이 겹침, 안내 문구 길이, 포커스 위치,
  라이트/다크 배경 대비
- [ ] 픽스처가 실사용과 닮았는지: 한글 파일명, 큰 파일,
  지저분한 폴더 구조

## 3. 빌드·패키지 (발행 전)

- [ ] Windows 크로스빌드 성공, exe 크기 기록 (급증 시 원인)
- [ ] 포터블 zip 구성 확인: exe, README.txt, 매뉴얼/FAQ 한영
- [ ] 이전 버전 백업 zip 유지
- [ ] 플러그인 소스 변경 시 재빌드 여부, 미변경 시 캐시 재사용

## 4. 발행 후 확인

- [ ] main CI와 태그 CI 모두 success, 커밋 해시 일치
- [ ] 릴리즈 자산 5개: 포터블 zip, 플러그인 zip 2개,
  viewshelf-plugins.json, viewshelf-update.json
- [ ] update.json의 zipSha256 = 실제 자산 digest
- [ ] plugins.json의 zipSha256 = 실제 플러그인 자산 digest,
  버전 표기 = 릴리즈 버전
- [ ] 릴리즈 본문 = docs/releases 노트와 동일, 버전 중복 없음
- [ ] draft/prerelease 아님, Latest 지정 확인

## 5. 실기기 확인 (Windows, 사용자 테스트 항목으로 명시)

자동 검사로 대체 불가. 미검증이면 릴리즈 보고에 그대로 적는다.

- [ ] 실제 Windows 실행, SmartScreen 경고 후 실행 가능
- [ ] 이전 버전에서 자동 업데이트 (다운로드, 해시 검증, 교체, 재시작)
- [ ] 이번 변경의 체감 동작 (예: 줌 속도, 핀치)
- [ ] 플러그인 설치/현상/PDF 렌더링 (해당 시)
- [ ] 실파일 케이스: 큰 PNG/WebP zip, RAW, SD/USB, 한글 경로

---

## v2.9.6 실행 기록 (2026-12-29)

| 항목 | 결과 |
|---|---|
| 버전 일치 (conf/Cargo/lock/CHANGELOG) | PASS, 2.9.6 |
| 릴리즈 노트 | PASS, 본문 버전 중복 없음, 한/영 |
| JS 문법 | PASS |
| core.test.js | PASS, 11/11 그룹 |
| frontend.test.js 종료 코드 | 0 (그러나 아래 참조) |
| frontend.test.js 그룹 실행 | **FAIL, 50/58 그룹만 실행** |
| qa cargo test | PASS, 105 passed |
| 로컬 zip 해시/무결성/exe | PASS, exe 18,956,800B, PE32+ x86-64, 버전 리소스 2.9.6 |
| main·태그 CI | PASS, 둘 다 success, 커밋 3cbb92d |
| 릴리즈 자산 5개 | PASS |
| update.json/plugins.json 해시 | PASS, 자산 digest와 일치, 플러그인 버전 2.9.6 |
| 릴리즈 본문 | PASS, 노트와 동일 |
| README SignPath 문구 | PASS, 없음 |
| 실기기 (줌 체감, 업데이트) | 미검증 |

### FAIL 상세: frontend 테스트 8개 그룹 미실행

안 돈 그룹: 선택/삭제, 선택 UX, 인라인 이름변경, 이름변경
시트, 검색, 검색 디바운스, 전체화면, 리더 경계/삭제.
약 610줄 구간 (test/frontend.test.js 1351~1960행 부근).

원인: 1510행의 "삭제 불가 종류는 토스트" 테스트가
`archive-chapter` 삭제를 await하는데, 챕터 삭제가 v2.8.5부터
외부 파일 전체 삭제로 지원되면서 확인 팝업이 열리고
Promise가 settle되지 않는다. 이벤트 루프가 비어 Node가
exit 0으로 조용히 종료하고, CI도 녹색으로 통과해 왔다.
즉 실사용 버그가 아니라 낡은 테스트 기대값 문제로 보인다.
다만 그 뒤 그룹들이 그동안 검증되지 않았으므로, 테스트를
현재 동작(팝업 표시 후 취소 등)에 맞게 고친 뒤 8개 그룹이
실제로 통과하는지 확인해야 한다. 그 과정에서 진짜 회귀가
드러날 수 있다.

재발 방지: scripts/release_check.py가 기대 로그 전 그룹
출력을 검사하므로, 같은 조용한 중단이 있으면 FAIL로 잡힌다.
CI 테스트 잡에도 이 검사를 넣는 것을 권장한다.

### 후속 조치 (2026-12-29)

- 낡은 기대값 3곳 수정: 챕터 삭제는 확인 팝업 후 취소로,
  컨텍스트 메뉴에 썸네일 다시 만들기 항목 추가 반영,
  테스트 DOM 스텁에 document.querySelector 추가.
- frontend.test.js 58/58 그룹 전부 실행·통과 확인.
  진짜 회귀는 드러나지 않았다.
- release_check.py에 --ci 모드 추가 (로컬 zip 검사만 생략),
  CI 테스트 잡이 `python3 scripts/release_check.py --ci`를
  돌리도록 변경. 워크플로에서 이 검사가 빠지면 프론트
  정적 테스트가 잡는다.
- 앱 코드 변경 없음. 패치 릴리즈는 내지 않는다.
