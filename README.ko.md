<p align="center"><img src="docs/icon.png" width="96" alt="ViewShelf icon"></p>

# ViewShelf

[English](README.md)

**이미지 컬렉션과 문서를 보는 Windows 포터블 뷰어 — 설치 없이 exe 파일 하나.**

압축파일과 폴더를 책장의 책처럼 훑어보고, 페이지 넘김 또는 세로 스크롤로 읽는 도구입니다.

![ViewShelf 목록 화면과 읽기 화면 미리보기](docs/preview.png)

**[⬇ 최신 릴리즈 다운로드](https://github.com/perhapsspy/ViewShelf/releases/latest)** · [사용 설명서](docs/MANUAL.ko.md) · [Q&A](docs/FAQ.ko.md)

<a href="https://www.buymeacoffee.com/perhapsspy" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" style="height: 60px !important;width: 217px !important;" ></a>

무료 오픈소스입니다. 쓸모가 있었다면 커피 한 잔으로 응원해 주시면 감사하겠습니다.

## 핵심 특징

- **설치 없이 exe 파일 하나** (Tauri v2 + Rust) — 설정과 썸네일은 exe 옆 `viewshelf.db` 파일 하나에 저장
- ZIP/CBZ·RAR/CBR·7z/CB7·TAR 계열 압축파일, 이미지 폴더, EPUB/TXT/DOCX/HWPX 문서 지원 — 확장자와 무관한 시그니처 판정, 분할 압축·압축 안의 압축 처리
- 페이지 넘김(한 장/두 장 펼침, 양방향)과 세로 스크롤, 비율 기반 자동 추정
- 표지 썸네일 목록 — 검색·정렬·분류 칩·중복 배지·인덱스 레일, 큰 폴더와 NAS 폴더의 스트리밍 표시
- 항목별 이어보기 — 표지 아래 진행 바, 열면 보던 위치부터 자동 재개
- 이름 바꾸기(인라인·패턴 일괄), 다중 선택 삭제, 탐색기 우클릭 메뉴, 드래그 앤 드롭
- 투명도 조절 가능한 글래스 UI, 한국어/영어 UI
- RAW 사진 미리보기와 컬링 — 별점·픽/리젝트·비교 보기·EXIF, XMP 사이드카 저장
- 선택 플러그인 — RAW 현상·PDF 렌더링은 앱 안에서 다운로드해 `plugins/` 폴더에 자동 배치 (해시 검증)
- 프라이버시 우선 — 업데이트 확인(설정으로 끌 수 있음)과 플러그인/업데이트 다운로드 클릭 외 네트워크 없음, 썸네일 기본 암호화, 진단 로그에 파일명·경로 없음

## 사용법

[최신 릴리즈](https://github.com/perhapsspy/ViewShelf/releases/latest)에서 `viewshelf-portable.zip`을 받아 `viewshelf.exe`를 원하는 곳에 두고 실행하시면 됩니다. zip 안에는 링크를 담은 `README.txt`와 설명서·Q&A 사본(`docs/`)도 들어 있습니다.

- 탐색기에서 압축파일/폴더 우클릭 → **ViewShelf로 열기**
- 앱 실행 후 **열기** 버튼 메뉴에서 폴더/파일 열기(`Ctrl+Shift+O`/`Ctrl+O`), 또는 창에 끌어다 놓기
- 업데이트: 시작 시 새 버전을 확인해(설정에서 끌 수 있음) 있으면 안내 바를 표시합니다. 다운로드와 exe 교체는 클릭하실 때만 해시 검증 후 진행되며, 이전 exe는 새 버전이 정상 시작할 때까지 `.exe.old`로 보관되고 재시작에 실패하면 복원됩니다. exe를 직접 교체하셔도 되며, 옆의 `viewshelf.db`가 설정을 이어받습니다. 구 코믹 뷰어(v1.x)에서 넘어오시는 경우, 같은 폴더에 `viewshelf.exe`를 두시는 것만으로 `comic-viewer.db`가 자동 마이그레이션됩니다.

> 코드 서명이 없어 SmartScreen 경고가 표시될 수 있습니다. "추가 정보 → 실행"으로 진행하시면 됩니다. 자세한 선택지는 [SmartScreen 경고](#smartscreen-경고-해결-방법)를 참고해 주세요. 실행에는 Microsoft Edge WebView2 런타임이 필요합니다 (Windows 10/11 기본 포함).

전체 문서: [사용 설명서](docs/MANUAL.ko.md) · [Q&A](docs/FAQ.ko.md)

---

## 자세히

### 지원 형식

- 압축파일: ZIP·CBZ·RAR·CBR·7z·CB7·TAR 계열(tar/tar.gz/tar.xz/tar.bz2/tar.zst/cbt), 분할 압축(`.part1.rar`, `.001` 등)과 중첩 압축 포함, 비밀번호 압축파일은 다이얼로그 입력
- 문서: EPUB(내장 표지·목차), TXT(CP949/UTF-8/UTF-16 인코딩 판정, 장 제목 분할), DOCX/HWPX(본문)
- 이미지: jpg, jpeg, png, webp, gif, avif, jxl, bmp, jfif, tif, tiff, hif/heic/heif (HEIF는 Windows HEIF 이미지 확장 사용), 숨김 파일과 `__MACOSX` 제외
- RAW 사진: CR2/CR3/NEF/ARW/DNG/ORF/RW2/PEF/RAF/SRW/3FR/FFF 등 내장 미리보기 표시, RAW+JPG 페어는 한 장으로 취급
- PDF: 선택 플러그인(pdfium) 설치 시 페이지 렌더링
- 압축파일 안 래퍼 폴더는 투명하게 해제, 화별 하위 폴더는 화 목록으로 표시
- 폴더 하나(또는 중첩 압축파일 하나)와 작은 정보 파일(`info.txt`, `.nfo` 등)만 든 압축파일은 바로 책으로 열리며, 정보 내용은 더보기 "정보"에서 확인하실 수 있습니다.

본문은 텍스트로만 렌더링되므로 스크립트와 외부 리소스가 실행되거나 로드되지 않습니다. PDF는 선택 플러그인(pdfium)을 설치하면 열립니다.

### 목록 화면

- 큰 폴더의 스트리밍 로딩 — 읽는 중 이동·취소 가능, 작업 우선순위는 직접 연 책 > 폴더 스캔 > 표지 썸네일
- 표지 그리드/리스트, 이름 검색, 정렬 — 보기 기준(파일명/제목/분류)과 정렬 순서 분리, 검색 범위와 ㄱ–ㅎ/A–Z 인덱스 레일은 보기 기준 연동, 자연 정렬(2화 < 10화), 폴더별 기억
- 파일명 앞 `[분류]`·`(분류)` 접두 분류는 칩으로 표시, 칩 클릭 시 해당 분류 검색
- 메타 정보(형식·크기·수정일) 표시와 무관한 폴더 배지(📁)·중복 배지 상시 표시 — 중복 판정은 같은 크기+정규화 이름 기준, 파일 해시 미사용 (NAS 비용 회피), 더보기에서 중복만 보기와 첫 번째를 제외한 중복 선택 지원
- 시작 화면의 최근 폴더(최대 12개)와 "보던 것", 각각 삭제 가능 — 설정에서 끄시면 저장분까지 삭제됩니다.
- 항목별 이어보기(기본 최대 200개, 설정에서 0~1000 조절) — 표지 아래 얇은 진행 바, 열면 자동 재개(텍스트 책은 스크롤 위치까지), 우클릭 "처음부터 열기"로 재시작, 마지막까지 읽으면 기록 삭제

### 읽기 화면

- 상·하단 플로팅 바 — 가장자리 호버/클릭 또는 `Tab`으로 표시, 📌 고정 가능, 기본 창 모드 시작과 크기/위치 기억, 전체화면은 `F`/`F11`/`Alt+Enter`
- `[` `]`로 인접한 권/화 이동 — 마지막/첫 페이지에서 한 번 더 넘기면 다음/이전 권으로 이동 (설정에서 끄기 가능)
- 한 장 보기는 항상 오른쪽이 다음, 방향 설정은 두 장 펼침에만 적용
- 화면 바깥 2/5 클릭으로 페이지 넘김, 가운데 1/5는 클릭 시 메뉴 토글·끌면 창 이동
- 더블클릭 확대 없음 — Ctrl+휠·`+`/`-`·돋보기(`G`) 사용
- 세로 스크롤 — 드래그+관성, 휠 배율·부드러움·마찰 조절 가능 (프리셋 포함)
- 읽기 더보기 — 돋보기·썸네일·탐색기에서 위치 열기(`Shift+E`)·압축파일 내용 보기(`E`, 추출 없이 목록, 페이지 항목 클릭으로 점프)·목차(`C`, 텍스트 책)·이 책 설정
- 책 단위 오버라이드(읽기 모드·인코딩·표지 오프셋·트리밍·이미지 보정·텍스트 모양) — 전역 기본값보다 우선, 그룹별/책 전체 초기화 가능

### 사진 컬링과 플러그인

- 별점 `0`~`5`, 픽 `P`, 리젝트 `X` — 사진 보기와 목록 선택 모두에서 동작, 별점 후 자동 다음 장 옵션
- 평가는 XMP 사이드카와 DB에 병행 저장되어 Lightroom/Bridge/Capture One과 공유 가능 (기존 사이드카 필드 보존)
- 필터 칩(전체/픽/리젝트/미평가/별점 이상), 리젝트 일괄 삭제, 표지 별점 배지
- 비교 보기 `C` — 2~4장 나란히, 줌/이동 동기화, 비교 중 평가 가능
- EXIF는 더보기 "정보"와 하단 한 줄 오버레이(설정), 히스토그램 표시(설정)
- RAW 현상·PDF는 선택 플러그인입니다. 안내 바나 설정에서 다운로드하시면 해시 검증 후 exe 옆 `plugins/` 폴더에 자동 배치됩니다. 플러그인은 시작 시가 아니라 처음 사용할 때 로드되므로 재시작 없이 적용됩니다. 수동 배치도 가능합니다. 릴리즈 zip을 그대로, 또는 그 안의 DLL을 exe 옆 `plugins/` 폴더(또는 설정 폴더의 `plugins/`)에 넣으시면 됩니다. zip은 처음 사용할 때 설치됩니다. 그 외 위치의 DLL은 탐색하지 않습니다. 이미 로드된 DLL을 교체한 경우 재시작이 필요하며 설정에 그렇게 표시됩니다.

### 정리 기능

- 이름 바꾸기: 목록 셀 인라인 편집, 또는 패턴 일괄 변경(찾기/바꾸기·접두/접미·번호·분류 표기)을 편집 가능한 시트에서 충돌 표시와 함께 적용, 되돌리기 1회, 확장자 기본 보호, 분할 압축파일은 조각 동시 변경
- 삭제: `Del` 휴지통, `Shift+Del` 영구 삭제 — 읽기 중 현재 권, 목록에서는 다중 선택(Ctrl/Shift+클릭, 러버밴드, 선택 모드, `Ctrl+A`) 일괄 삭제

NAS처럼 휴지통을 쓸 수 없는 위치에서는 첫 확인부터 영구 삭제로 표시됩니다. 화나 중첩 압축파일을 삭제하면 압축파일 내부 항목만 지울 수 없으므로 바깥 파일 전체가 삭제되고, 삭제 후 다음 권은 바깥 목록의 다음 항목입니다. 복사/이동/새 폴더/압축 풀기는 탐색기의 영역이라 넣지 않았습니다.
- ZIP 변환: 단일 압축파일은 더보기 메뉴에서 일반 ZIP으로 변환할 수 있습니다(큰 비ZIP 압축파일은 변환을 제안합니다). 변환은 **원본 파일을 교체**하고 이미지만 남깁니다. info 텍스트나 ComicInfo 같은 이미지 외 항목은 사라지고 비밀번호도 해제됩니다. 실행 전에 확인 창에서 이 내용과 사라지는 이미지 외 항목 개수를 알려드립니다. 화, 중첩 압축파일, 여러 권이 든 컨테이너는 변환할 수 없고, 중복 항목명이 있거나 일반 ZIP 한계(총/단일 4GB, 65,535개)를 넘으면 거부합니다.

### 단축키

앱에서 `?` 또는 `H`를 누르시면 전체 목록이 나오고, `Alt`를 누르고 계시면 버튼에 힌트 배지가 표시됩니다. 핵심만 정리하면 다음과 같습니다.

| 키 | 동작 |
|---|---|
| ← → / Space / PgDn / PgUp | 페이지 넘김 / 스크롤 |
| `[` `]` | 이전/다음 권·화 |
| Ctrl+O / Ctrl+Shift+O | 파일 열기 / 폴더 열기 |
| Ctrl+F | 목록 검색 |
| F / F11 / Alt+Enter | 전체화면 |
| Del / Shift+Del | 삭제: 휴지통 / 영구 |
| Esc | 단계적으로 뒤로 (팝업 → 전체화면 → 읽기 → 상위 폴더 → 시작 화면) |
| 0~5 / P / X | 사진 별점 / 픽 / 리젝트 |
| C | 사진 비교 보기 (2~4장 선택) |

### 탐색기 우클릭 메뉴

첫 실행 시 압축파일(12종)·폴더·폴더 배경에 자동 등록됩니다. `HKCU\Software\Classes\...`에 저장하므로 관리자 권한이 필요 없고, 기본 더블클릭 연결은 건드리지 않습니다. exe를 옮기시면 다음 실행 때 새 경로로 갱신되며, 등록/해제는 설정에서 하실 수 있습니다. EPUB/TXT/DOCX/HWPX는 등록 대상이 아니므로 목록이나 드래그 앤 드롭으로 열어 주세요.

### 설정·캐시·개인정보

- `viewshelf.db`(SQLite, exe 옆)에 설정·썸네일·최근 폴더·이어보기·폴더별 보기·책 설정 저장 — 해당 폴더에 쓸 수 없으면 `%APPDATA%\ViewShelf\` 사용, DB 삭제 시 전부 초기화
- 썸네일: 상한(기본 200MB·2,000개·30일)과 LRU 삭제, 기본 암호화(ChaCha20-Poly1305, 키는 Windows DPAPI로 래핑), 설정에서 일괄 비우기 가능
- 페이지 캐시는 `%TEMP%\viewshelf-cache\` — 압축파일은 열 때 목록만 조회하고 페이지는 볼 때만 추출하므로, 수 GB짜리 파일도 바로 열립니다.
- 저장된 압축파일 비밀번호는 DPAPI로 감싸 보관, 기본 꺼짐

다만 7-Zip은 비밀번호를 `-p` 명령줄 인자로만 받으므로, 추출 중 같은 사용자의 다른 프로세스가 프로세스 목록에서 이를 볼 수 있습니다. 이는 7-Zip 방식의 한계입니다.

**DB에는 경로가 평문으로 저장되므로**(최근 폴더, 이어보기, 책 설정, 경로를 포함한 사진 평가 마크, 변환 제안을 닫은 경로) DB 파일 자체는 공유용이 아닙니다. 반면 진단 로그 `viewshelf.log`에는 **파일명·경로·제목이 전혀 없어** 문제 신고 시 그대로 공유하셔도 됩니다. 네트워크는 시작 시 업데이트 확인(설정에서 끌 수 있음)과 플러그인/업데이트 다운로드 버튼을 누르실 때만 공식 릴리즈 자산 조회에 사용되며, 그 외 전송은 없습니다.

### 동작 방식

- 프론트엔드: vanilla JS, IPC는 Tauri 경유
- 압축 해제: exe에 임베드된 7-Zip 콘솔 바이너리를 첫 사용 시 `%TEMP%`에 풀어 실행 — 배포물은 exe 하나로 유지
- 열기 = 항목 목록 조회만, 현재 페이지 최우선 추출·다음 페이지 프리페치·점프 시 취소
- EPUB: ZIP 구조를 직접 파싱해 본문·목차·표지만 추출

## 빌드

저장소에는 바이너리가 없습니다. 빌드 입력 두 가지를 먼저 받아오거나 생성해 주세요 (둘 다 gitignore 대상).

```bash
python3 scripts/fetch_vendor.py   # vendor/7z.exe + vendor/7z.dll (7-Zip 26.06 고정, SHA-256 검증)
python3 scripts/fetch_libraw.py   # LibRaw 202611 스냅샷 소스 (커밋 고정, SHA-256 검증)
python3 scripts/build_libraw.py   # vendor/libraw/libraw.dll (정적 CRT)
pip install pillow
python3 scripts/make_icon.py      # src-tauri/icons/* + src/icon.png
```

GitHub Actions(`.github/workflows/build.yml`)도 Windows 러너에서 같은 단계를 거쳐 포터블 zip을 올리고, `v*` 태그를 푸시하면 릴리즈로 발행합니다.

Windows (Rust stable MSVC, VS Build Tools C++, WebView2, Python 3):

```powershell
python scripts\fetch_vendor.py
pip install pillow; python scripts\make_icon.py
cd src-tauri; cargo build --release --locked
# 포터블 zip 패키징은 저장소 루트에서:
#   python scripts\release.py --exe src-tauri\target\release\viewshelf.exe
```

Linux 크로스 빌드는 clang/lld·cargo-xwin·시스템 `7z`/`7zz`를 더해 `src-tauri`에서 `cargo xwin build --release --locked --target x86_64-pc-windows-msvc`를 실행하시면 됩니다.

QA 픽스처는 `python3 qa/make_fixtures.py`로 재생성합니다 (Pillow + py7zr, `qa/FIXTURES.md` 참조). 의존성을 바꾸시면 `python3 scripts/gen-licenses.py`로 임베드 라이선스 목록을 다시 생성해 주세요.

```
src/            프론트엔드 (vanilla JS): 브리지, 순수 로직, 화면별 모듈
src-tauri/src/  Rust: 목록 스캔/압축파일/텍스트 책, DB, 삭제, 이름 바꾸기, 우클릭 메뉴
vendor/         임베드되는 7z.exe / 7z.dll 과 라이선스 (받아오는 것, 저장소에 없음)
docs/           사용 설명서와 Q&A (한/영)
qa/             픽스처 생성기와 QA 하네스
```

## 라이선스

ViewShelf 본체는 [MIT 라이선스](LICENSE)로 배포됩니다.

- **7-Zip** (`vendor/7z.exe`, `vendor/7z.dll`): Igor Pavlov 제작, 버전 26.06 (x64), https://www.7-zip.org/ 에서 입수 — GNU LGPL + unRAR 라이선스 제한(일부 BSD 2/3-Clause) 하에 배포, 전문은 `vendor/License-7zip.txt` 참고
  - `7z.exe` SHA256: `dc0493429fe28136fcb177a0e77c9875cbb3b0bff5f2f8eeba4df302e98cef76`
  - `7z.dll` SHA256: `500db9eb17f3c21b729ba41dd02ecfe1823da05028c7e4ba129084cc74cc364e`
- **LibRaw** (RAW 플러그인 zip 안의 `libraw.dll`): 202611 스냅샷(0.23.0-Snapshot202611, 커밋 `42f89c165763272a5482a254c446337f8048e0df`), https://github.com/LibRaw/LibRaw 에서 입수 (스냅샷 안내 https://www.libraw.org/node/2882). 안정판 0.22.3 대신 스냅샷을 고정한 이유는 니콘 HE/HE* NEF 현상과 니콘 ZR 지원이 스냅샷에만 있기 때문. LGPL-2.1 / CDDL-1.0 이중 라이선스 중 LGPL로 배포, 별도 DLL 동적 로드, 라이선스 전문은 플러그인 zip에 포함. 소스는 `scripts/fetch_libraw.py`(커밋 고정, SHA-256 검증)와 `scripts/build_libraw.py`로 재현 가능
- Tauri 및 Rust 크레이트: 각 패키지의 라이선스 — 전체 목록은 앱 설정 "정보" 섹션에 임베드

unRAR 제한상 RAR 압축 알고리즘 재현에는 사용할 수 없습니다 (이 앱은 해제만 합니다).

## Code signing policy (코드 서명 정책)

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

이 정책에 따른 코드 서명을 준비 중입니다. 서명된 릴리즈가 발행되기 전까지 현재 다운로드 파일에는 서명이 없습니다 ([SmartScreen 경고 해결 방법](#smartscreen-경고-해결-방법) 참고). 서명 대상은 이 저장소의 소스로 프로젝트의 GitHub Actions 워크플로에서 빌드한 바이너리뿐입니다.

팀 역할 (단일 메인테이너 프로젝트):

- Authors/committers (작성자/커미터): Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Reviewers (리뷰어): Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Approvers (승인자): Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))

개인정보 정책: ViewShelf에는 텔레메트리, 분석, 크래시 리포팅이 없으며, 사용자의 파일, 파일명, 경로 등 개인정보를 어떤 네트워크 시스템으로도 전송하지 않습니다. 네트워크는 시작 시 GitHub Releases 업데이트 확인(설정에서 끌 수 있음)과 사용자가 직접 클릭한 플러그인/업데이트 다운로드에만 사용됩니다.

## SmartScreen 경고 해결 방법

exe에 서명이 없어 SmartScreen 경고가 표시될 수 있습니다. 선택지는 효과 범위가 서로 다릅니다.

1. **차단 해제 (개인 사용, 가장 간단):** zip 우클릭 → 속성 → "차단 해제" 체크 → 확인 후 압축 해제. 새 버전마다 반복이 필요합니다.
2. **자체 서명 + 로컬 신뢰 등록 (이 PC 한정):** `scripts/sign-selfsigned.ps1`이 exe에 서명하고 이 PC 신뢰 저장소에 등록합니다. Windows SDK의 signtool이 필요하고, 새 exe마다 다시 서명해야 합니다.
3. **정식 코드 서명 (배포용):** Azure Artifact Signing(월 $9.99부터, 개인은 미국/캐나다만·한국은 조직만), OV 인증서(연 $99~$300 수준, 하드웨어 토큰/클라우드 HSM 필요), EV(연 $300 이상, 2024년부터 즉시 통과 안 됨). 정식 서명을 해도 평판이 쌓이기 전에는 경고가 표시됩니다.

## 변경 이력

[CHANGELOG.md](CHANGELOG.md) 참고.
