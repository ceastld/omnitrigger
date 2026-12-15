import json
import unittest
from unittest.mock import patch

import ci_scope


HEAD = "a" * 40
BASE = "b" * 40
REPO = "test/omnitrigger"
PUSH = dict(GITHUB_EVENT_NAME="push", GITHUB_REF="refs/heads/main",
            GITHUB_REPOSITORY=REPO, GITHUB_SHA=HEAD, PUSH_BEFORE=BASE)
TAG = dict(PUSH, GITHUB_REF="refs/tags/v0.3.5")
SUCCESS = dict(event="push", head_sha=HEAD, head_branch="main", conclusion="success",
               head_repository=dict(full_name=REPO), path=".github/workflows/ci.yml")


class ScopeTests(unittest.TestCase):
    @patch("ci_scope.git", return_value=HEAD.encode())
    @patch("ci_scope.subprocess.check_output")
    def test_release_reuses_only_successful_main_push_on_identical_commit(self, request, _git):
        def check(**changes):
            request.return_value = json.dumps({"workflow_runs": [dict(SUCCESS, **changes)]})
            return ci_scope.can_skip("release", TAG)

        self.assertTrue(check())
        for change in [dict(head_sha=BASE), dict(event="pull_request"), dict(head_branch="dev"),
                       dict(path="other.yml"), dict(head_repository=dict(full_name="fork/repo")),
                       dict(conclusion="failure"), dict(conclusion="cancelled"), dict(conclusion=None)]:
            with self.subTest(change=change):
                self.assertFalse(check(**change))
        request.return_value = '{"workflow_runs":[]}'
        self.assertFalse(ci_scope.can_skip("release", TAG))

    def test_manual_runs_pull_requests_and_unverified_commits_keep_checks(self):
        for event in ["workflow_dispatch", "pull_request"]:
            for stage in ["scripts", "release"]:
                self.assertFalse(ci_scope.can_skip(stage, dict(PUSH, GITHUB_EVENT_NAME=event)))
        with patch("ci_scope.git", return_value=BASE.encode()):
            self.assertFalse(ci_scope.can_skip("release", TAG))
            self.assertFalse(ci_scope.can_skip("scripts", PUSH))

    @patch("ci_scope.git", return_value=HEAD.encode())
    @patch("ci_scope.passed_main_ci")
    def test_publish_dispatch_reuses_only_verified_tag_commits(self, passed, _git):
        dispatch = dict(TAG, GITHUB_EVENT_NAME="workflow_dispatch", PUBLISH="true")
        passed.return_value = True
        self.assertTrue(ci_scope.can_skip("release", dispatch))
        passed.assert_called_once_with(REPO, HEAD)
        for change in [dict(PUBLISH="false"), dict(GITHUB_REF="refs/heads/v0.3.5"),
                       dict(GITHUB_EVENT_NAME="pull_request")]:
            self.assertFalse(ci_scope.can_skip("release", dict(dispatch, **change)))
        passed.return_value = False
        self.assertFalse(ci_scope.can_skip("release", dispatch))

    @patch("ci_scope.passed_main_ci")
    def test_only_known_unrelated_changes_with_a_green_parent_skip_scripts(self, passed):
        def check(paths, parent=BASE, green=True):
            passed.return_value = green
            with patch("ci_scope.git", side_effect=[HEAD.encode(), parent.encode(), paths]):
                return ci_scope.can_skip("scripts", PUSH)

        docs = b"docs/releases/v0.3.5.md\0"
        self.assertTrue(check(docs + b"crates/omnitrigger-app/src/sync_ui.rs\0"))
        passed.assert_called_with(REPO, BASE)
        self.assertFalse(check(docs, green=False))
        self.assertFalse(check(docs, parent="c" * 40))
        for path in [b"crates/omnitrigger-app/src/main.rs", b"tools/js-engine-probe/Cargo.toml",
                     b"tests/test.mjs", b"examples/actions/file.js", b".github/workflows/ci.yml",
                     b"unknown"]:
            self.assertFalse(check(docs + path + b"\0"))

    def test_only_workspace_package_versions_are_ignored(self):
        for path, prefix in [("Cargo.toml", b"[workspace.package]"),
                             ("Cargo.lock", b'name = "omnitrigger-sync-server"'),
                             ("tools/js-engine-probe/Cargo.lock", b'name = "omnitrigger-core"')]:
            old = prefix + b'\nversion = "0.3.4"\n'
            new = prefix + b'\nversion = "0.3.5"\n'
            for extra, expected in [(b"", True), (b'features = ["new"]\n', False)]:
                with patch("ci_scope.git", side_effect=[path.encode() + b"\0", old, new + extra]):
                    self.assertEqual(ci_scope.unrelated_to_scripts(BASE, HEAD), expected)
        dep = b'name = "external"\nversion = "'
        with patch("ci_scope.git", side_effect=[b"Cargo.lock\0", dep + b'1.2.3"', dep + b'1.2.4"']):
            self.assertFalse(ci_scope.unrelated_to_scripts(BASE, HEAD))
