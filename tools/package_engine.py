"""UED(Universal Engine Dock)に登録して使う思考エンジンとして配る zip を作る。

使い方: python tools/package_engine.py <版> <コードネーム>
例:     python tools/package_engine.py v1.0.0 Rydia

配布物に入れるのはコミット済みのものだけにしたいので、未コミットの変更が無い作業ツリー(タグを取り出したものなど)で走らせる。
配布用に、C ランタイムを静的につなぎ、自分のフォルダの名前を exe に残さないようにビルドする。
"""

import json
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# 配る重み(打ち方の名前 → ファイル)。先頭が、登録の時に「評価の重み」で渡すおすすめ
STYLES = {"alice": "alice.toml", "fenrir": "fenrir.toml", "garruk": "garruk.toml", "birds": "birds.toml", "noel": "noel.toml", "edge": "edge.toml", "rocbouquet": "rocbouquet.toml", "kain": "kain.toml", "rydia": "rydia.toml"}


# 表示名・版・説明の一覧。UED の「エンジンの登録」の「重み…」の画面が読む(bot は読まない)
WEIGHTS_LIST = ROOT / "config" / "weights" / "weights.json"


def check_weights_list() -> None:
    """重みの一覧(weights.json)に、配る重みがちょうど全部あるか確かめる。"""
    listed = [item["file"] for item in json.loads(WEIGHTS_LIST.read_text(encoding="utf-8"))["weights"]]
    if sorted(listed) != sorted(STYLES.values()):
        sys.exit(f"weights.json の重みと、配る重みが違います: {sorted(set(listed) ^ set(STYLES.values()))}")


def main() -> None:
    version, codename = sys.argv[1], sys.argv[2]
    dirty = subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    if dirty:
        sys.exit("未コミットの変更があります。コミット済みのものだけを配るため、きれいな作業ツリーで走らせてください")
    check_weights_list()
    home = Path.home()
    env = dict(os.environ)
    env["RUSTFLAGS"] = " ".join(
        [
            "-C target-feature=+crt-static",
            f"--remap-path-prefix={ROOT}=kasugai",
            f"--remap-path-prefix={home}=home",
        ]
    )
    env["CARGO_PROFILE_RELEASE_DEBUG"] = "0"
    env["CARGO_PROFILE_RELEASE_STRIP"] = "true"
    target = ROOT / "target" / "engine_release"
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "tetrisai-bot", "--target-dir", str(target)],
        cwd=ROOT, env=env, check=True,
    )

    out = target / "dist"
    if out.exists():
        shutil.rmtree(out)
    folder = out / "kasugai"
    folder.mkdir(parents=True)
    shutil.copy(target / "release" / "tetrisai-bot.exe", folder / "tetrisai-bot.exe")
    for file in STYLES.values():
        shutil.copy(ROOT / "config" / "weights" / file, folder / file)
    shutil.copy(WEIGHTS_LIST, folder / WEIGHTS_LIST.name)
    # 打ち方(bot の --opening の style=名前)→ 重みのファイル。bot は --config と同じフォルダのこのファイルを読む
    lines = ["# 打ち方の名前 → 重みのファイル(このフォルダの中)。bot の --opening に「style=名前」を混ぜると、",
             "# --config の代わりにここで引いたファイルを読む"]
    lines += [f'{name} = "{file}"' for name, file in STYLES.items()]
    (folder / "styles.toml").write_text("\n".join(lines) + "\n", encoding="utf-8")
    shutil.copy(ROOT / "LICENSE", folder / "LICENSE")
    readme = (ROOT / "tools" / "engine_release" / "README.txt").read_text(encoding="utf-8")
    (out / "README.txt").write_text(readme.replace("{version}", version).replace("{codename}", codename),
                                    encoding="utf-8")

    archive = target / f"kasugai-{version}-{codename.lower()}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for path in sorted(out.rglob("*")):
            if path.is_file():
                z.write(path, path.relative_to(out))
    print(archive)


if __name__ == "__main__":
    main()
