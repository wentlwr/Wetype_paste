"""Choose the version once and stamp only the runner's copy of the manifests."""

import os
import re
import subprocess
import tomllib
from pathlib import Path

STABLE = re.compile(r"v(\d+)\.(\d+)\.(\d+)")
TAG = re.compile(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?")
CARGO = Path("Cargo.toml")
LOCK = Path("Cargo.lock")
ANDROID = Path("android/app/build.gradle.kts")


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def next_version(base, tags):
    """Use a newer source version as-is, otherwise bump the highest stable tag."""
    if not STABLE.fullmatch("v" + base):
        raise ValueError("main 自动发布需要 X.Y.Z 格式的基础版本")
    versions = [tuple(map(int, m.groups())) for tag in tags if (m := STABLE.fullmatch(tag))]
    if not versions or max(versions) < tuple(map(int, base.split("."))):
        return base
    major, minor, patch = max(versions)
    return f"{major}.{minor}.{patch + 1}"


def replace_one(text, pattern, value):
    result, count = re.subn(pattern, lambda m: m[1] + str(value), text, flags=re.MULTILINE)
    if count != 1:
        raise ValueError(f"Expected one matching version field, found {count}: {pattern}")
    return result


def stamp(base, version, run_number):
    # Cargo --locked requires the package entry in Cargo.lock to agree.
    old = re.escape(base)
    cargo = replace_one(CARGO.read_text(), rf'^(version *= *"){old}(?=")', version)
    lock = replace_one(LOCK.read_text(), rf'^(name = "wetype-paste"\nversion = "){old}(?=")', version)
    gradle = replace_one(ANDROID.read_text(), rf'^( +versionName *= *"){old}(?=")', version)
    code = int(re.search(r"^ +versionCode *= *(\d+)", gradle, re.MULTILINE)[1]) + run_number
    gradle = replace_one(gradle, r"^( +versionCode *= *)\d+", code)
    CARGO.write_text(cargo)
    LOCK.write_text(lock)
    ANDROID.write_text(gradle)
    print(f"wetype-paste {version}, Android versionCode {code}")


def main():
    auto = os.environ["GITHUB_EVENT_NAME"] == "push" and os.environ["GITHUB_REF"] == "refs/heads/main"
    tag = None
    if auto:
        # The workflow holds the release queue lock. A retry of a published
        # commit must neither allocate another version nor replace its assets.
        for existing in git("tag", "--points-at", "HEAD").splitlines():
            if STABLE.fullmatch(existing):
                tag = existing
                break
    else:
        tag = (os.environ.get("INPUT_TAG") or os.environ["GITHUB_REF"]).removeprefix("refs/tags/")
        if not TAG.fullmatch(tag):
            raise ValueError("发布标签应为 vX.Y.Z，可带预发布或构建后缀")
        ref = f"refs/tags/{tag}^{{commit}}"
        if os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch":
            git("checkout", "--detach", ref)
        elif git("rev-parse", ref) != git("rev-parse", "HEAD"):
            raise ValueError("推送后标签指向已变化")

    if tag:
        state = subprocess.run(
            ["gh", "release", "view", tag, "--json", "isDraft", "--jq", ".isDraft"],
            capture_output=True, text=True,
        )
        if state.returncode == 0 and state.stdout.strip() == "false":
            print(f"{tag} 已发布，跳过重复构建。")
            return

    base = tomllib.loads(CARGO.read_text())["package"]["version"]
    if not tag:
        tag = "v" + next_version(base, git("tag", "--list", "v*").splitlines())
    version = tag[1:]
    if not auto and version != base:
        raise ValueError(f"{tag} 与 Cargo.toml 版本 {base} 不一致")
    stamp(base, version, int(os.environ["GITHUB_RUN_NUMBER"]))
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print(f"tag={tag}", f"version={version}", f"revision={git('rev-parse', 'HEAD')}", sep="\n", file=out)


if __name__ == "__main__":
    main()
