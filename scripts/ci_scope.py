"""仅在有同仓库 main 推送的成功记录时复用检查。"""
import json
import os
import re
import subprocess
import sys


# 新文件和未列出的共享模块默认运行所有专项。重命名按删除和新增分别判断。
NON_SCRIPT_DIRS = ("docs/", "site/", "design/", "crates/omnitrigger-sync/",
                   "crates/omnitrigger-sync-server/", "crates/omnitrigger-app/src/sync_client/")
NON_SCRIPT_FILES = {
    "AGENTS.md", "README.md", "CONTRIBUTING.md", "SECURITY.md", "THIRD_PARTY_NOTICES.md",
    "crates/omnitrigger-app/src/appearance.rs",
    "crates/omnitrigger-app/src/appearance_ui.rs",
    "crates/omnitrigger-app/src/process_picker.rs",
    "crates/omnitrigger-app/src/quick_search/settings_sections.rs",
    "crates/omnitrigger-app/src/sync_client.rs",
    "crates/omnitrigger-app/src/sync_ui.rs",
}
VERSION_FILES = {"Cargo.toml", "Cargo.lock", "tools/js-engine-probe/Cargo.lock"}


def normalized_version(path, content):
    # 仅忽略工作区自身的版本号，第三方依赖版本或构建选项变化仍需全面验证。
    prefix = (rb'^\[workspace\.package\]' if path == "Cargo.toml"
              else rb'^name = "omnitrigger-(?:actions|app|core|sync|sync-server|windows)"')
    return re.sub(b"(" + prefix + rb'\nversion = )"\d+\.\d+\.\d+"$', rb'\1""', content, flags=re.M)


def git(*args):
    return subprocess.check_output(["git", *args], timeout=30)


def unrelated_to_scripts(base, head):
    files = git("diff", "--no-renames", "--name-only", "-z", base, head).decode().split("\0")
    for path in filter(None, files):
        if path in NON_SCRIPT_FILES or path.startswith(NON_SCRIPT_DIRS):
            continue
        if path not in VERSION_FILES:
            return False
        old = normalized_version(path, git("show", f"{base}:{path}"))
        new = normalized_version(path, git("show", f"{head}:{path}"))
        if old != new:
            return False
    return True


def passed_main_ci(repo, sha):
    result = subprocess.check_output([
        "gh", "api", f"repos/{repo}/actions/workflows/ci.yml/runs"
        f"?branch=main&event=push&head_sha={sha}&per_page=1",
    ], timeout=20)
    runs = json.loads(result)["workflow_runs"]
    if not runs:
        return False
    run = runs[0]
    return (run["head_sha"] == sha and run["head_branch"] == "main" and run["event"] == "push"
            and run["path"] == ".github/workflows/ci.yml" and run["conclusion"] == "success"
            and run["head_repository"]["full_name"] == repo)


def can_skip(stage, env):
    dispatch = (stage == "release" and env["GITHUB_EVENT_NAME"] == "workflow_dispatch"
                and env.get("PUBLISH") == "true")
    if env["GITHUB_EVENT_NAME"] != "push" and not dispatch:
        return False
    head = git("rev-parse", "HEAD").decode().strip()
    if head != env["GITHUB_SHA"]:
        return False
    if stage == "release":
        return env["GITHUB_REF"].startswith("refs/tags/v") and passed_main_ci(env["GITHUB_REPOSITORY"], head)
    if stage != "scripts" or env["GITHUB_REF"] != "refs/heads/main":
        return False
    base = env.get("PUSH_BEFORE", "")
    # 仅对单次提交走快速路径。多提交、浅克隆缺失父提交或前一次推送被取消均保留全量检查。
    return (re.fullmatch("[a-f0-9]{40}", base) is not None
            and git("rev-parse", "HEAD^").decode().strip() == base
            and unrelated_to_scripts(base, head) and passed_main_ci(env["GITHUB_REPOSITORY"], base))


if __name__ == "__main__":
    try:
        skip = can_skip(sys.argv[1], os.environ)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        print(f"无法核验已有检查，执行完整检查 ({type(error).__name__})")
        skip = False
    print("复用已通过的检查" if skip else "执行完整检查")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"skip={str(skip).lower()}", file=output)
