"""配布ページ（GitHub Pages）を組み立てる。

site/ を出力先へ写し、index.html の {{...}} を最新のリリースの情報で埋める。
リリースがあれば、アプリが新しい版を確かめるための latest.json も書く。

使い方: python scripts/build-site.py <リリースの JSON> <出力先>
  リリースの JSON は `gh api repos/<所有者>/<リポジトリ>/releases/latest` の出力。
  リリースがまだ無ければ空のオブジェクト（{}）を渡す。
"""

import json
import shutil
import sys
from pathlib import Path

PAGE_URL = "https://spideraircrafts.github.io/audio-swapper/"
RELEASES_URL = "https://github.com/SpiderAircrafts/audio-swapper/releases"


def asset_url(release: dict, suffix: str) -> str:
    """名前が suffix で終わる配布物の URL。無ければ Releases の一覧"""
    for asset in release.get("assets", []):
        if asset["name"].endswith(suffix):
            return asset["browser_download_url"]
    return RELEASES_URL


def main() -> None:
    release_path, out = Path(sys.argv[1]), Path(sys.argv[2])
    release = json.loads(release_path.read_text(encoding="utf-8") or "{}")
    # 下書きや先行版は載せない（latest は公開された正式版だけを返すが、念のため確かめる）
    if release.get("draft") or release.get("prerelease"):
        release = {}
    version = release.get("tag_name", "").removeprefix("v")

    root = Path(__file__).resolve().parent.parent / "site"
    if out.exists():
        shutil.rmtree(out)
    shutil.copytree(root, out)

    values = {
        "VERSION": version,
        "SETUP_URL": asset_url(release, "-setup.exe"),
        "PORTABLE_URL": asset_url(release, "-portable.zip"),
        "SUMS_URL": asset_url(release, "SHA256SUMS.txt"),
        "RELEASE_URL": release.get("html_url", RELEASES_URL),
    }
    index = out / "index.html"
    html = index.read_text(encoding="utf-8")
    for key, value in values.items():
        html = html.replace("{{" + key + "}}", value)
    if "{{" in html:
        raise SystemExit("index.html に埋めていない {{...}} が残っています")
    index.write_text(html, encoding="utf-8", newline="\n")

    if version:
        latest = {"version": version, "url": PAGE_URL}
        (out / "latest.json").write_text(json.dumps(latest), encoding="utf-8")
    print(f"版: {version or '（リリースなし）'} → {out}")


if __name__ == "__main__":
    main()
