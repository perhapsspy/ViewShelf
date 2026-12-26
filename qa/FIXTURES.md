# QA fixtures & fake7z

Fixtures are not in the repo (gitignored). Regenerate:
`pip install pillow py7zr && python3 make_fixtures.py`
(writes into `fixtures/` next to it; optional `pyzipper`,
`pillow-avif-plugin`, `pillow-jxl-plugin` for real AVIF/JXL/AES).
Known password for all password fixtures: **qa1234**
(pre-existing `password.7z` is older, password unknown, only kept for the
"does not hang/crash" case; recreated as qa1234 if deleted).

## New fixtures (next-version features)

| fixture | content |
|---|---|
| `disguised-zip.cbr` | ZIP bytes, .cbr name |
| `disguised-7z.zip` | 7z bytes, .zip name |
| `disguised-noext` | ZIP bytes, no extension |
| `disguised-zip.cb7` | ZIP bytes, .cb7 name |
| `cp949-names.zip` | entry names raw CP949 bytes, UTF-8 flag clear (`1화/001.jpg`, `페이지 003.jpg`) |
| `shiftjis-names.zip` | entry names raw Shift-JIS bytes, UTF-8 flag clear (`第1話/001.jpg`, `ページ003.jpg`) |
| `password-plain.7z` | 7z, content encrypted, header plain (listable, `Encrypted = +`) |
| `password-header.7z` | 7z, header encrypted (not listable without password) |
| `password-aes.zip` | WinZip AES zip (pyzipper) |
| `password-zipcrypto.zip` | traditional ZipCrypto zip (hand-rolled writer; stdlib can decrypt) |
| `split.7z.001` / `.002` | real 7z byte-split in two |
| `split-rar.part1.rar` / `.part2.rar` | **ZIP bytes** byte-split — no RAR encoder available; tests volume joining + signature handling, not RAR decoding |
| `nested-chapters.zip` | zip containing `01화.zip`, `02화.zip` (3 pages each) |
| `nested-mixed.zip` | 2 jpg + `부록.zip` (3 png) |
| `book.tar`, `book.tar.gz`, `book.tar.xz`, `book.cbt` | tar family (cbt = tar bytes) |
| `avif.zip`, `jxl.zip`, `avif-jxl-mixed.zip` | real AVIF/JXL encodes (pillow-avif/jxl plugins; sample bytes embedded in make_fixtures.py as fallback) |
| `comicinfo.cbz` | ComicInfo.xml (Title 테스트 만화, Series, Writer, Manga=YesAndRightToLeft, Pages) + 3 jpg |
| `long-names.zip` | 8-level deep path (~199 chars), 109-char and 204-char file names |

## fake7z.py

Signature-based format detection (extension ignored), split-volume
joining (`.001…`, `.part1…`; non-first volume = error), tar/gz/xz/bz2,
nested archives listed as plain entries, `-p` password handling
(header-encrypted list failure / content-encrypted extract failure,
exit 2 + "Wrong password", `Encrypted = +/-` in `-slt` output).

Legacy zip names: with `-sccUTF-8` decoded via `FAKE7Z_CODEPAGE`
(default `cp949`, i.e. Korean Windows) and printed UTF-8; without it
(or `FAKE7Z_RAW_NAMES=1`) raw name bytes go to stdout verbatim.
Extraction accepts decoded/mojibake/cp949/shift_jis spellings.
`FAKE7Z_WINDOWS=1` backslash listing and `FAKE7Z_SLOW=1` 30s sleep kept.

AES-zip extraction needs pyzipper importable (`pip install pyzipper`;
local checkouts may keep it in `/home/hatch/pylibs-qa` or
`/tmp/qa-pylibs`, both are added to sys.path if present).

## Running

- `./run_fake7z_tests.sh` — fake7z alone, no backend (63 checks).
- `./run_qa.sh` — backend matrix. Existing 19 + new already-passing
  cases must pass; `FUTURE-*` cases encode expected behavior after the
  backend features land and only fail the script under
  `QA_STRICT_FUTURE=1`. Password-entry cases pass `QA_PASSWORD=qa1234`;
  `qa/src/main.rs` must forward it once the backend API accepts one.
  Rebuild first: `cargo build` in `qa/` (PATH needs `~/.cargo/bin`).
| `evil-traversal.zip` | `../evil.jpg`, `sub/../../evil2.jpg`, `001.jpg` — containment |
| `evil-at.tar` | `@001.jpg` + `002.jpg` — 7z listfile-name routing |
| `evil-symlink.tar` | `001.jpg` symlink → `/etc/passwd` + `002.jpg` — symlink refusal |

Runtime-generated hostile cases (declared-size-lie bomb, 100k+ entries,
listing flood via `FAKE7Z_FLOOD=1`, batch caps) live in the QA
harness `sec-test` mode, not as fixture files.
