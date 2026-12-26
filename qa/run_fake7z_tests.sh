#!/bin/bash
# Standalone fake7z checks (no backend): list/extract every fixture type,
# password success/failure, split joining, codepage output modes.
cd "$(dirname "$0")"
F=./fake7z.py
pass=0; fail=0
ok()   { echo "PASS | $1"; pass=$((pass+1)); }
bad()  { echo "FAIL | $1"; fail=$((fail+1)); }
# list_ok name fixture [extra args...]
list_ok() { local n="$1"; shift; if "$F" l -slt -sccUTF-8 "$@" >/dev/null 2>&1; then ok "$n"; else bad "$n"; fi; }
list_err() { local n="$1"; shift; if "$F" l -slt -sccUTF-8 "$@" >/dev/null 2>&1; then bad "$n"; else ok "$n"; fi; }
# extract_ok name fixture entry [extra args...]
extract_ok() {
  local n="$1" fixture="$2" entry="$3"; shift 3
  rm -rf /tmp/fake7z-out
  if "$F" x -y -sccUTF-8 -o/tmp/fake7z-out "$@" -- "fixtures/$fixture" "$entry" >/dev/null 2>&1 \
     && [ -n "$(find /tmp/fake7z-out -type f 2>/dev/null)" ]; then ok "$n"; else bad "$n"; fi
}
extract_err() {
  local n="$1" fixture="$2" entry="$3"; shift 3
  rm -rf /tmp/fake7z-out
  if "$F" x -y -sccUTF-8 -o/tmp/fake7z-out "$@" -- "fixtures/$fixture" "$entry" >/dev/null 2>&1; then bad "$n"; else ok "$n"; fi
}

for f in plain.zip book.cbz book.7z solid.7z disguised-zip.cbr disguised-7z.zip \
         disguised-noext disguised-zip.cb7 cp949-names.zip shiftjis-names.zip \
         nested-chapters.zip nested-mixed.zip book.tar book.tar.gz book.tar.xz \
         book.cbt avif.zip jxl.zip avif-jxl-mixed.zip comicinfo.cbz long-names.zip \
         split.7z.001 split-rar.part1.rar; do
  list_ok "목록 $f" -- "fixtures/$f"
done
list_err "깨진 파일 목록 실패" -- fixtures/broken.zip
list_err "분할 002 직접 열기 실패" -- fixtures/split.7z.002
list_err "분할 part2 직접 열기 실패" -- fixtures/split-rar.part2.rar

extract_ok "추출 disguised-zip.cbr" disguised-zip.cbr 001.jpg
extract_ok "추출 disguised-7z.zip" disguised-7z.zip 001.jpg
extract_ok "추출 disguised-noext" disguised-noext 001.jpg
# Real 7z opens one layer: tar.gz lists/extracts the inner tar only.
extract_ok "추출 tar.gz(내부 tar)" book.tar.gz book.tar
extract_ok "추출 tar.xz(내부 tar)" book.tar.xz book.tar
extract_ok "추출 cbt" book.cbt 001.jpg
extract_ok "추출 분할 7z" split.7z.001 001.jpg
extract_ok "추출 분할 rar흉내(zip)" split-rar.part1.rar 001.jpg
extract_ok "추출 중첩 내부 zip" nested-chapters.zip "01화.zip"
extract_ok "추출 avif" avif.zip 001.avif
extract_ok "추출 jxl" jxl.zip 001.jxl
extract_ok "추출 CP949 이름(디코드)" cp949-names.zip "페이지 003.jpg"
extract_ok "추출 Shift-JIS 이름(디코드)" shiftjis-names.zip "ページ003.jpg" 
# shift_jis decode needs the codepage env to list that way; extraction
# matching accepts any known decoding regardless.
if FAKE7Z_CODEPAGE=shift_jis "$F" l -slt -sccUTF-8 -- fixtures/shiftjis-names.zip | grep -q "ページ003.jpg"; then
  ok "Shift-JIS 목록 UTF-8 변환(FAKE7Z_CODEPAGE=shift_jis)"
else bad "Shift-JIS 목록 UTF-8 변환"; fi
if "$F" l -slt -sccUTF-8 -- fixtures/cp949-names.zip | grep -q "페이지 003.jpg"; then
  ok "CP949 목록 UTF-8 변환(-sccUTF-8)"
else bad "CP949 목록 UTF-8 변환"; fi
if "$F" l -slt -- fixtures/cp949-names.zip | grep -q "페이지"; then
  bad "CP949 목록 원본 바이트(변환 안 됨)"
else ok "CP949 목록 원본 바이트(변환 안 됨)"; fi
if FAKE7Z_WINDOWS=1 "$F" l -slt -sccUTF-8 -- fixtures/wrapper.zip | grep -q '내 책\\001.webp'; then
  ok "FAKE7Z_WINDOWS 역슬래시"
else bad "FAKE7Z_WINDOWS 역슬래시"; fi

# passwords: known password is qa1234
for f in password-plain.7z password-aes.zip password-zipcrypto.zip; do
  list_ok "비밀번호 목록 가능 $f" -- "fixtures/$f"
  if "$F" l -slt -sccUTF-8 -- "fixtures/$f" | grep -q "Encrypted = +"; then
    ok "Encrypted 필드 $f"; else bad "Encrypted 필드 $f"; fi
  extract_err "비밀번호 없이 추출 실패 $f" "$f" 001.jpg
  extract_err "틀린 비밀번호 추출 실패 $f" "$f" 001.jpg -pwrong
  extract_ok "맞는 비밀번호 추출 $f" "$f" 001.jpg -pqa1234
done
list_err "헤더 암호화 목록 실패(무비밀번호)" -- fixtures/password-header.7z
list_err "헤더 암호화 목록 실패(틀린 비밀번호)" -pwrong -- fixtures/password-header.7z
list_ok "헤더 암호화 목록 성공(맞는 비밀번호)" -pqa1234 -- fixtures/password-header.7z
extract_ok "헤더 암호화 추출 성공" password-header.7z 001.jpg -pqa1234
extract_err "헤더 암호화 추출 실패(틀린 비밀번호)" password-header.7z 001.jpg -pwrong

echo "---- fake7z pass=$pass fail=$fail"
[ "$fail" -eq 0 ]
