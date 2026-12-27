#!/usr/bin/env python3
"""Build the v2.8.5 user test set zip.

Contents: synthetic RAW photos (embedded previews, Korean
filenames, RAW+JPG pair, similar shots for compare), EXIF JPEGs,
a PDF sample, the RAW/PDF plugin zips + manifest, and a Korean
checklist. Output: ~/workspace/your_files/viewshelf-v2.8.5-testset.zip
(override with --out).
"""
import argparse, os, sys, zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "qa"))
from raw_fixture import synthetic_raw, exif_jpeg, minimal_pdf  # noqa: E402

CHECKLIST = """ViewShelf v2.8.5 테스트 체크리스트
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

2. 사진 평가
- [ ] 사진 클릭 시 하단 별점 바 (별 5개 + ⚑ 픽 + ✕ 리젝트 + ◐ 현상)
- [ ] 별 클릭 평가, 평가 후 다음 장 이동
- [ ] 평가 바 주변을 잘못 눌러도 페이지가 넘어가지 않는지
- [ ] 목록 표지에 별점/픽/리젝트 배지, 사진 옆 .xmp 생성

3. 대비 (배경색 흰색)
- [ ] 설정에서 배경색을 흰색으로: 다운로드/변환 버튼, 별점,
      픽/리젝트 아이콘이 잘 보이는지
- [ ] 어두운 배경에서도 같은지

4. 변환 (원본 교체)
- [ ] 작은 압축파일은 변환 안내가 뜨지 않는지
- [ ] 더보기(⋯) 메뉴 "빠른 형태로 교체"로 수동 변환되는지
- [ ] 변환 후 원본 파일이 교체되고 복사본이 남지 않는지
- [ ] 변환 안내 바가 다른 파일/목록으로 이동하면 사라지는지

5. v2.8.5 수정 확인
- [ ] 변환 실행 전 확인 창에 원본 교체, 사라지는 이미지 외 항목
      개수, 비밀번호 해제가 표시되고 취소가 기본 포커스인지
- [ ] 화/중첩 압축파일/컨테이너에는 변환 메뉴가 없는지
- [ ] JPG 사진에 RAW 배지가 붙지 않는지, JPG만 있는 폴더와 이미지
      직접 열기에서도 별점 바가 보이는지
- [ ] 페이지 이동/웹툰 스크롤 시 별점 바가 현재 사진으로 바뀌는지
- [ ] 설정 패널 뒤 글자가 비치지 않는지, 흰 페이지 위 글래스 바
      글자가 읽히는지
- [ ] 리더에서 Tab: 메뉴 표시와 첫 버튼 포커스, Esc로 바 메뉴가
      먼저 닫히는지
- [ ] 설정/도움말이 열린 동안 뒤쪽 단축키가 동작하지 않는지
- [ ] 화 삭제 후 다음 권이 바깥 목록의 다음 항목인지
- [ ] 목록 커서 링이 하나만 보이는지, 선택 바가 좁은 창에서
      줄바꿈되는지

6. 기타
- [ ] 열기 버튼 옆 ⌂ 홈 버튼으로 시작 화면 복귀
- [ ] 설정의 보던 것은 개수만 표시 (목록 없음)
- [ ] 기존 압축파일(ZIP 등)과 EPUB/TXT 회귀 확인
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.expanduser(
        "~/workspace/your_files/viewshelf-v2.8.5-testset.zip"))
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
