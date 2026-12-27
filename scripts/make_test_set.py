#!/usr/bin/env python3
"""Build the v2.9.0 user test set zip.

Contents: synthetic RAW photos (embedded previews, Korean
filenames, RAW+JPG pair, similar shots for compare), EXIF JPEGs,
a PDF sample, the RAW/PDF plugin zips + manifest, and a Korean
checklist. Output: ~/workspace/your_files/viewshelf-v2.9.0-testset.zip
(override with --out).
"""
import argparse, os, sys, zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "qa"))
from raw_fixture import synthetic_raw, exif_jpeg, minimal_pdf  # noqa: E402

CHECKLIST = """ViewShelf v2.9.0 테스트 체크리스트
==================================

준비 (zip을 앱으로 열지 말 것)
- viewshelf-portable.zip을 풀어 viewshelf.exe 실행
- 이 테스트 세트 zip도 탐색기에서 풀기
- 앱 상단 "열기"로 푼 폴더 안의 "사진" 폴더를 열기

1. 플러그인 수동 배치 (zip 그대로)
- [ ] 이 세트의 plugins 폴더를 viewshelf.exe 옆에 그대로 복사
      (zip을 풀지 않아도 됨)
- [ ] RAW 사진을 열면 안내 바 없이 배지가 "RAW 현상됨"인지
- [ ] sample.pdf가 열리고 2페이지 렌더링되는지
- [ ] 설정(고급 > 플러그인)에 두 플러그인 "설치됨" 표시

2. LibRaw 현상 (v2.9.0)
- [ ] 실제 카메라 RAW(CR2/CR3/NEF/ARW 등)가 있으면 열어보기:
      미리보기가 아닌 현상 결과인지, 색이 자연스러운지
- [ ] 한글 파일명 RAW도 현상되는지
- [ ] plugins 폴더에서 libraw.dll만 지우면 설정에 의존 DLL
      없음 표시, 사진은 미리보기로 열리는지
- [ ] RAW 플러그인 zip 안에 LICENSE-LibRaw.txt가 있는지

3. 사진 평가
- [ ] 사진 클릭 시 하단 별점 바 (별 5개 + ⚑ 픽 + ✕ 리젝트 + ◐ 현상)
- [ ] 별 클릭 평가, 평가 후 다음 장 이동
- [ ] 목록 표지에 별점/픽/리젝트 배지, 사진 옆 .xmp 생성
- [ ] 비교보기: 2~4장 선택 후 비교, 평가 대상 표시와 전환

4. 회귀
- [ ] 중첩 압축 콜렉션 바로 열기, 리더 삭제, 다음권 이동
- [ ] 폴더 보기 전환(콜렉션/목록), 영상 썸네일과 기본 플레이어 재생
- [ ] 기존 압축파일(ZIP 등)과 EPUB/TXT 열기
- [ ] 방향키 목록 이동과 엔터 열기, 홈 버튼
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.expanduser(
        "~/workspace/your_files/viewshelf-v2.9.0-testset.zip"))
    args = ap.parse_args()
    releases = os.path.join(ROOT, "releases")
    photos = [
        ("사진/한강 노을.dng", synthetic_raw(seed=1, label="hangang")),
        ("사진/한강 노을.jpg", exif_jpeg(seed=1, label="hangang pair")),
        ("사진/비슷한 컷 A.CR2", synthetic_raw(seed=5, label="similar A")),
        ("사진/비슷한 컷 B.CR2", synthetic_raw(seed=6, label="similar B")),
        ("사진/비슷한 컷 C.NEF", synthetic_raw(seed=7, label="similar C")),
        ("사진/IMG_0002.ARW", synthetic_raw(seed=2, label="arw")),
        ("사진/IMG_0003.RAF", synthetic_raw(seed=3, label="raf")),
        ("사진/exif-sample.jpg", exif_jpeg(seed=4, label="exif")),
        ("사진/일반 사진.jpg", exif_jpeg(seed=8, label="plain")),
        ("sample.pdf", minimal_pdf(2)),
    ]
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with zipfile.ZipFile(args.out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in photos:
            z.writestr(name, data)
        for name in ("viewshelf-plugin-raw.zip", "viewshelf-plugin-pdf.zip",
                     "viewshelf-plugins.json"):
            path = os.path.join(releases, name)
            if not os.path.isfile(path):
                print(f"missing {path}; run package_plugins.py first",
                      file=sys.stderr)
                return 1
            z.write(path, f"plugins/{name}")
        z.writestr("테스트-체크리스트.txt", CHECKLIST)
    print(args.out, os.path.getsize(args.out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
