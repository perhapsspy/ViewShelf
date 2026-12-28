<p align="center"><img src="docs/icon.png" width="96" alt="ViewShelf icon"></p>

# ViewShelf

[English](README.md)

**이미지 컬렉션과 문서를 보는 Windows 포터블 뷰어. 설치 없이 exe 하나.**

![ViewShelf 목록 화면과 읽기 화면 미리보기](docs/preview.png)

**[⬇ 다운로드](https://github.com/perhapsspy/ViewShelf/releases/latest)** · [사용 설명서](docs/MANUAL.ko.md) · [Q&A](docs/FAQ.ko.md)

<a href="https://www.buymeacoffee.com/perhapsspy" target="_blank"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" style="height: 60px !important;width: 217px !important;" ></a>

무료 오픈소스. 쓸모 있었다면 커피 한 잔 후원 가능.

## 핵심 특징

- exe 하나 (Tauri v2 + Rust). 설정과 썸네일은 exe 옆 `viewshelf.db`에 저장
- 압축파일과 폴더를 표지 목록으로 표시. 페이지 넘김과 세로 스크롤
- 항목별 이어보기, 표지 아래 진행 바
- 검색, 정렬, 분류 칩, 중복 배지, 인덱스 레일
- 이름 바꾸기, 다중 선택 삭제, 탐색기 우클릭 메뉴, 드래그 앤 드롭
- RAW 미리보기와 컬링: 별점, 픽/리젝트, 비교 보기, EXIF, XMP 사이드카
- RAW 현상과 PDF는 선택 플러그인. 앱 안에서 해시 검증 후 다운로드
- 투명도 조절 글래스 UI, 한국어/영어

## 사용법

1. [최신 릴리즈](https://github.com/perhapsspy/ViewShelf/releases/latest)에서 `viewshelf-portable.zip` 다운로드
2. `viewshelf.exe`를 원하는 곳에 두고 실행
3. 탐색기 우클릭, **열기** 버튼(`Ctrl+O` / `Ctrl+Shift+O`), 드래그 앤 드롭으로 열기

업데이트는 시작 시 확인 (설정에서 끄기 가능). 다운로드와 exe 교체는 클릭 시에만 해시 검증 후 진행.

> 코드 서명 없음. SmartScreen 경고 시 "추가 정보 → 실행". WebView2 필요 (Windows 10/11 기본 포함).

자세한 내용은 [사용 설명서](docs/MANUAL.ko.md)와 [Q&A](docs/FAQ.ko.md) 참고.

## 지원 형식

- 압축파일: ZIP/CBZ, RAR/CBR, 7z/CB7, TAR 계열. 분할, 중첩, 비밀번호 지원
- 문서: EPUB, TXT, DOCX, HWPX. PDF는 선택 플러그인
- 이미지: jpg, png, webp, gif, avif, jxl, bmp, tif, hif/heic/heif
- RAW: CR2/CR3, NEF, ARW, DNG, ORF, RW2, PEF, RAF, SRW, 3FR, FFF

확장자가 아닌 파일 시그니처로 판정.

## 개인정보

- 텔레메트리, 분석, 크래시 리포팅 없음
- 네트워크는 시작 시 업데이트 확인과 직접 클릭한 다운로드뿐
- 썸네일 기본 암호화. 진단 로그에 파일명과 경로 없음
- 경로는 `viewshelf.db`에 평문 저장. DB 파일 공유 금지

## 빌드

```bash
python3 scripts/fetch_vendor.py   # 7-Zip 고정 버전, SHA-256 검증
pip install pillow
python3 scripts/make_icon.py
cd src-tauri && cargo build --release --locked
```

Windows 빌드에는 Rust stable MSVC, VS Build Tools C++, WebView2, Python 3 필요. GitHub Actions가 포터블 zip을 빌드하고, `v*` 태그 푸시 시 릴리즈 발행.

## 라이선스

[MIT](LICENSE).

- 7-Zip 26.06 x64 (Igor Pavlov), 압축 해제용 임베드. LGPL과 unRAR 제한 적용. https://www.7-zip.org/
- LibRaw 202611 스냅샷 (RAW 플러그인), 니콘 HE/HE*와 ZR 지원 목적. LGPL-2.1, 별도 DLL. https://github.com/LibRaw/LibRaw
- Tauri와 Rust 크레이트는 각 라이선스 적용. 전체 목록은 앱 정보 화면에 표시

## Code signing policy (코드 서명 정책)

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

서명 준비 중. 서명된 릴리즈 발행 전까지 다운로드는 미서명 상태. 서명 대상은 이 저장소 소스를 GitHub Actions로 빌드한 바이너리뿐.

- Authors/committers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Reviewers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))
- Approvers: Kyoungup Jung ([@perhapsspy](https://github.com/perhapsspy))

개인정보 정책: 텔레메트리와 개인정보 전송 없음. 네트워크는 시작 시 업데이트 확인(끄기 가능)과 직접 클릭한 플러그인/업데이트 다운로드뿐.

## 변경 이력

[CHANGELOG.md](CHANGELOG.md) 참고.
