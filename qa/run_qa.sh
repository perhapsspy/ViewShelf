#!/bin/bash
# QA matrix: each fixture must resolve/get-pages as expected.
# Build first:  cargo build --manifest-path Cargo.toml   (binary: target/debug/qa)
# New-feature cases are split in two:
#   check  = passes against the current backend, must keep passing
#   future = expected once the backend feature lands; reported but not
#            counted as failure unless QA_STRICT_FUTURE=1
cd "$(dirname "$0")"
export COMIC_VIEWER_7Z="$PWD/fake7z.py"
pass=0; fail=0; fpass=0; ffail=0
run_case() { # fixture [env...] -> stdout in $out
  local fixture="$1"; shift
  rm -rf cache-qa
  out=$(env "$@" timeout 60 ./target/debug/qa "fixtures/$fixture" "$PWD/cache-qa" 2>&1)
}
check() { # name fixture expect_substring [env...]
  local name="$1" fixture="$2" expect="$3"; shift 3
  run_case "$fixture" "$@"
  if echo "$out" | grep -qF "$expect"; then
    echo "PASS | $name"; pass=$((pass+1))
  else
    echo "FAIL | $name (expected: $expect)"; echo "$out" | head -4; fail=$((fail+1))
  fi
}
future() { # name fixture expect_substring [env...]
  local name="$1" fixture="$2" expect="$3"; shift 3
  run_case "$fixture" "$@"
  if echo "$out" | grep -qF "$expect"; then
    echo "FUTURE-PASS | $name"; fpass=$((fpass+1))
  else
    echo "FUTURE-FAIL | $name (expected after backend: $expect)"
    echo "$out" | head -3; ffail=$((ffail+1))
  fi
}
check_absent() { # name fixture absent_substring [env...]
  local name="$1" fixture="$2" absent="$3"; shift 3
  run_case "$fixture" "$@"
  if echo "$out" | grep -qF "$absent"; then
    echo "FAIL | $name (should not contain: $absent)"; fail=$((fail+1))
  else
    echo "PASS | $name"; pass=$((pass+1))
  fi
}

# ---- existing 19 ----
check "일반 ZIP" plain.zip "GET_PAGES OK 3"
check "CBZ" book.cbz "GET_PAGES OK 3"
check "7z WebP" book.7z "GET_PAGES OK 3"
check "7z 솔리드+래퍼" solid.7z "GET_PAGES OK 3"
check "WebP 전용 zip" webp-only.zip "GET_PAGES OK 3"
check "애니메이션 WebP zip" anim-webp.zip "GET_PAGES OK 3"
check "JPG/PNG/WebP 혼합" mixed.zip "GET_PAGES OK 3"
check "래퍼 중첩 zip" wrapper.zip "GET_PAGES OK 3"
check "챕터 중첩 zip" chapters.zip "chapters=3"
check "이미지 폴더" imgfolder "pages=4"
check "WebP 폴더" webpfolder "pages=4"
check "시리즈 폴더(라이브러리)" series "type=library"
check "한글/공백/괄호 파일명" "한글 공백 (괄호) [대괄호].zip" "GET_PAGES OK 3"
check "작가 태그 파일명" "[작가명] 제목 (완결).zip" "GET_PAGES OK 3"
check "큰 아카이브 400페이지" big.zip "pages=400"
check "Windows식 역슬래시 목록" wrapper.zip "GET_PAGES OK 3" FAKE7Z_WINDOWS=1
check "깨진 압축파일 오류 표시" broken.zip "RESOLVE ERR"
check "이미지 없는 압축파일 안 TXT 열기" no-images.zip "textBook"
check "비밀번호 파일 오류(죽지 않음)" password.7z "ERR"

# ---- new fixtures: already passing on current backend ----
check "확장자 위장 ZIP내용.cbr" disguised-zip.cbr "GET_PAGES OK 3"
check "확장자 위장 7z내용.zip" disguised-7z.zip "GET_PAGES OK 3"
check "CP949 파일명 zip" cp949-names.zip "1화/001.jpg"
check "CP949 파일명 추출" cp949-names.zip "GET_PAGES OK 3"
check "Shift-JIS 파일명 zip(일본 코드페이지)" shiftjis-names.zip "第1話/001.jpg" FAKE7Z_CODEPAGE=shift_jis
check "비밀번호 7z 헤더비암호화 무비밀번호 오류" password-plain.7z "PASSWORD_REQUIRED"
check "비밀번호 7z 헤더암호화 무비밀번호 오류" password-header.7z "RESOLVE ERR"
check "비밀번호 AES zip 무비밀번호 오류" password-aes.zip "PASSWORD_REQUIRED"
check "비밀번호 ZipCrypto 무비밀번호 오류" password-zipcrypto.zip "PASSWORD_REQUIRED"
check "분할 rar 흉내 part1(zip 대체)" split-rar.part1.rar "GET_PAGES OK 3"
check "AVIF zip" avif.zip "GET_PAGES OK 3"
check "ComicInfo 포함 cbz 열림" comicinfo.cbz "GET_PAGES OK 3"
check "긴 파일명/깊은 중첩" long-names.zip "pages=4"

# ---- new features: expected after backend implementation ----
check "확장자 없는 ZIP 시그니처 판정" disguised-noext "GET_PAGES OK 3"
check "확장자 위장 ZIP내용.cb7" disguised-zip.cb7 "GET_PAGES OK 3"
check "분할 7z .001" split.7z.001 "GET_PAGES OK 3"
check_absent "분할 part2 스캔에서 숨김" split-rar.part1.rar "archive:split-rar.part2"
check "중첩 아카이브 챕터(zip 안 zip 2개)" nested-chapters.zip "chapters=2"
check "중첩 아카이브 혼합(이미지+zip)" nested-mixed.zip "chapters=2"
check "중첩 같은이름+info.txt 바로 열기" "이미지콜렉션.zip" "type=book pages=3 chapters=0"
check "같은 이름 중첩 zip+info.txt 한 번에 열림" "이미지콜렉션.zip" "GET_PAGES OK 3"
check "TAR" book.tar "GET_PAGES OK 3"
check "TAR.GZ" book.tar.gz "GET_PAGES OK 3"
check "TAR.XZ" book.tar.xz "GET_PAGES OK 3"
check "CBT(tar 내용)" book.cbt "GET_PAGES OK 3"
check "JXL zip" jxl.zip "GET_PAGES OK 3"
check "AVIF/JXL/JPG 혼합" avif-jxl-mixed.zip "pages=3"
check "ComicInfo 제목 메타데이터" comicinfo.cbz "테스트 만화"
# Password entry: harness passes QA_PASSWORD=qa1234; qa/src/main.rs must
# forward it once the backend API accepts a password.
check "비밀번호 7z 헤더비암호화 입력" password-plain.7z "GET_PAGES OK 3" QA_PASSWORD=qa1234
check "비밀번호 7z 헤더암호화 입력" password-header.7z "GET_PAGES OK 3" QA_PASSWORD=qa1234
check "비밀번호 AES zip 입력" password-aes.zip "GET_PAGES OK 3" QA_PASSWORD=qa1234
check "비밀번호 ZipCrypto 입력" password-zipcrypto.zip "GET_PAGES OK 3" QA_PASSWORD=qa1234


# ---- v1.1.0 regression: Korean titles ending in digits (char-boundary panic) ----
check "한글+숫자 파일명 열기" "벙어리123.zip" "GET_PAGES OK 3"
check "한글+숫자1 파일명 열기" "제목1.zip" "GET_PAGES OK 3"
check "한글+숫자 스캔 목록" "koreandigit" "type=library"
check "한글+숫자 스캔 항목수" "koreandigit/벙어리123.zip" "SCAN parent 4 items"
check "./ 접두 엔트리 zip" dotprefix.zip "GET_PAGES OK 3"
check "점 폴더 엔트리 zip" dotfolder.zip "GET_PAGES OK 3"

check "경로 탐색 엔트리 격리" evil-traversal.zip "GET_PAGES OK 3"
check "@ 엔트리 tar 열림" evil-at.tar "GET_PAGES OK 2"
check "심링크 엔트리 제외, 나머지 열림" evil-symlink.tar "GET_PAGES OK 1"

# ---- v1.2.0 single-file DB (settings + thumbnails) ----
db_out=$(./target/debug/qa db-test "$PWD/cache-dbtest" 2>&1)
for expect in "DBTEST enc-roundtrip=true" "DBTEST plain-absent=true" \
  "DBTEST cap count=3 oldest-evicted=true" "DBTEST expiry=true" \
  "DBTEST decrypt-all encrypted=0 readable=true" \
  "DBTEST foreign settings-ok=true" "DBTEST foreign thumb-miss=true" \
  "DBTEST foreign rows-kept=true" "DBTEST foreign new-thumb-skipped=true" \
  "DBTEST home thumb-revived=true" \
  "DBTEST migrate imported=1 readable=true dirs-gone=true" \
  "DBTEST corrupt init=recreated" "DBTEST corrupt backups=1" \
  "DBTEST h1 kept-after-init=true" "DBTEST h1 enforced-after-policy=true" \
  "DBTEST oversize-refused=true" \
  "DBTEST pw roundtrip=true" "DBTEST pw plain-absent=true" \
  "DBTEST pw foreign-none=true" "DBTEST pw home-roundtrip=true" \
  "DBTEST pw erased=true" "DBTEST corrupt backups-capped=true" \
  "DBTEST schema old-init=ok" \
  "DBTEST schema old-settings-kept=true" \
  'DBTEST folder-view save=true get=Some(("author", "desc"))' \
  "DBTEST resume save=true load=true" \
  "DBTEST resume clear=true gone=true" \
  "DBTEST schema reset-init=schema_reset" \
  "DBTEST schema reset-settings-kept=true" \
  "DBTEST DONE"; do
  if echo "$db_out" | grep -qF "$expect"; then
    echo "PASS | DB $expect"; pass=$((pass+1))
  else
    echo "FAIL | DB $expect"; echo "$db_out" | head -20; fail=$((fail+1))
  fi
done
rm -rf cache-dbtest

# ---- v2.8.0 photo/PDF/plugin ----
photo_out=$(timeout 120 ./target/debug/qa photo-test "$PWD/fixtures" "$PWD/cache-phototest" 2>&1)
for expect in "PHOTOTEST scan photos=3 paired=1" \
  "PHOTOTEST preview ok=true w=1200 h=800" \
  "PHOTOTEST jpeg-exif ok=true" \
  "PHOTOTEST xmp wrote=true rating=4 flag=pick preserved=true" \
  "PHOTOTEST pdf-item found=true" \
  "PHOTOTEST pdf-open err=PLUGIN_PDF_MISSING" \
  "PHOTOTEST plugin-hash state=hash_mismatch" \
  "PHOTOTEST plugin-local-zip installed=true state=installed before-use=false" \
  "PHOTOTEST xmp-label kept=true neg-rating=0 neg-flag=reject" \
  "PHOTOTEST convert-refuse chapter=convert_unsupported_kind dup=convert_duplicate_entries nonimage=1" \
  "PHOTOTEST convert-replace ok=true files=1" \
  "PHOTOTEST DONE"; do
  if echo "$photo_out" | grep -qF "$expect"; then
    echo "PASS | PHOTO $expect"; pass=$((pass+1))
  else
    echo "FAIL | PHOTO $expect"; echo "$photo_out" | head -20; fail=$((fail+1))
  fi
done
rm -rf cache-phototest

# ---- security regression (hostile archives) ----
sec_out=$(timeout 300 ./target/debug/qa sec-test "$PWD/cache-sectest" "$PWD/fixtures" 2>&1)
for expect in "SECTEST traversal served=true contained=true no-escape=true" \
  "SECTEST at-entry served=true" "SECTEST symlink excluded=true served=true" \
  "SECTEST bomb refused=true fast=true staging-clean=true" \
  "SECTEST many-entries refused=true" \
  "SECTEST listing-flood refused=true fast=true" \
  "SECTEST batch-cap capped=true" "SECTEST xml-entity fast=true" \
  "SECTEST parse-cap truncated=true len=100000" "SECTEST DONE"; do
  if echo "$sec_out" | grep -qF "$expect"; then
    echo "PASS | SEC $expect"; pass=$((pass+1))
  else
    echo "FAIL | SEC $expect"; echo "$sec_out" | head -20; fail=$((fail+1))
  fi
done
rm -rf cache-sectest

echo "---- pass=$pass fail=$fail future-pass=$fpass future-fail=$ffail"
if [ "$fail" -ne 0 ]; then exit 1; fi
if [ "$QA_STRICT_FUTURE" = "1" ] && [ "$ffail" -ne 0 ]; then exit 1; fi
exit 0
