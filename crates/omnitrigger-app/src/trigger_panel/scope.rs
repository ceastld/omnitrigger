//! 面板只在呼出时采样。筛选取得焦点、鼠标经过卡片或后台更新状态时沿用同一份应用上下文。
use crate::settings::{ActionSpec, Binding};
use omnitrigger_core::{ProcessScope, TriggerSpec, WindowRole};
use omnitrigger_windows::ShortcutTarget;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PanelApplication {
    pub process: Option<String>,
    pub role: WindowRole,
}

impl PanelApplication {
    fn matches(&self, scope: &ProcessScope) -> bool {
        scope.is_global()
            || scope
                .normalized()
                .is_ok_and(|scope| scope.matches(self.process.as_deref(), self.role))
    }

    pub(super) fn label(&self) -> &str {
        match self.role {
            WindowRole::Desktop => "桌面",
            WindowRole::Taskbar => "任务栏",
            _ => self.process.as_deref().unwrap_or("未识别应用"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PanelTarget {
    pub window: Option<ShortcutTarget>,
    pub foreground: PanelApplication,
    pub pointer: PanelApplication,
}

impl PanelTarget {
    pub fn capture(
        window: Option<ShortcutTarget>,
        point: Option<(i32, i32)>,
        bindings: &[Binding],
    ) -> Self {
        let foreground = window
            .and_then(|target| omnitrigger_windows::shortcut_target_scene_context(target).ok())
            .map(|(process, role)| PanelApplication {
                process: Some(process),
                role,
            })
            .unwrap_or_default();
        let mut pointer = PanelApplication::default();
        if bindings
            .iter()
            .any(|binding| !binding.spec.pointer_scope.is_global())
        {
            if let Some(point) =
                point.or_else(|| omnitrigger_windows::capture_adjustment_point().ok())
            {
                let (process, role) = omnitrigger_windows::pointer_scene_context(point);
                pointer = PanelApplication { process, role };
            }
        }
        Self {
            window,
            foreground,
            pointer,
        }
    }

    pub fn matches(&self, spec: &TriggerSpec) -> bool {
        self.foreground.matches(&spec.process_scope) && self.pointer.matches(&spec.pointer_scope)
    }

    /// 先列出此时匹配的场景，再列全局项。两组各自保持绑定顺序。
    pub fn actions<'a>(&self, bindings: &'a [Binding]) -> Vec<&'a Binding> {
        let (mut scoped, global): (Vec<_>, Vec<_>) = bindings
            .iter()
            .filter(|binding| {
                !matches!(binding.action, ActionSpec::ShowPanel) && self.matches(&binding.spec)
            })
            .partition(|binding| is_scoped(&binding.spec));
        scoped.extend(global);
        scoped
    }

    pub fn check_window(&self) -> Result<ShortcutTarget, String> {
        let target = self
            .window
            .ok_or("无法确认呼出面板前的窗口，已取消动作。")?;
        omnitrigger_windows::ensure_shortcut_target(target)?;
        if let Some(process) = &self.foreground.process {
            let (current, role) = omnitrigger_windows::shortcut_target_scene_context(target)?;
            if *process != current || self.foreground.role != role {
                return Err("呼出面板后应用已切换，已取消动作。".into());
            }
        }
        Ok(target)
    }
}

fn is_scoped(spec: &TriggerSpec) -> bool {
    !spec.process_scope.is_global() || !spec.pointer_scope.is_global()
}

pub(crate) fn scope_label(binding: &Binding) -> Option<String> {
    let spec = &binding.spec;
    if !is_scoped(spec) {
        return None;
    }
    let fallback = if spec.pointer_scope.is_global() {
        "当前应用"
    } else {
        "指针窗口"
    };
    Some(
        binding
            .context
            .authored(spec)
            .0
            .unwrap_or(fallback)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::decode_for_tests;

    fn app(process: &str) -> PanelApplication {
        PanelApplication {
            process: Some(process.to_owned()),
            role: WindowRole::Application,
        }
    }

    fn ids(target: &PanelTarget, bindings: &[Binding]) -> Vec<u64> {
        target.actions(bindings).iter().map(|b| b.spec.id).collect()
    }

    #[test]
    fn panel_uses_compiled_scenes_then_global_and_hides_its_own_shortcut() {
        let mut bindings =
            decode_for_tests(include_str!("../../../../examples/application-panel.json"));
        let mut target = PanelTarget::default();
        assert_eq!(ids(&target, &bindings), [2]);
        target.foreground = app("MsEdge.EXE");
        assert_eq!(ids(&target, &bindings), [3, 2]);
        assert_eq!(scope_label(&bindings[2]).as_deref(), Some("browser"));
        assert_eq!(scope_label(&bindings[1]), None);
        bindings[3].enabled = false;
        target.foreground = app("CODE");
        assert_eq!(ids(&target, &bindings), [4, 2]);
        target.foreground = app("code-helper.exe");
        assert_eq!(ids(&target, &bindings), [2]);
    }

    #[test]
    fn panel_checks_both_windows_and_does_not_relax_a_deny_list_for_unknown_processes() {
        let mut bindings =
            decode_for_tests(include_str!("../../../../examples/application-scopes.json"));
        bindings[0].spec.process_scope.deny = vec!["Notepad.exe".into()];
        bindings[1].spec.pointer_scope.allow = vec!["Chrome".into()];
        let mut target = PanelTarget::default();
        assert!(ids(&target, &bindings).is_empty());
        target.foreground = app("Code.exe");
        assert_eq!(ids(&target, &bindings), [1]);
        target.pointer = app("CHROME.exe");
        assert_eq!(ids(&target, &bindings), [1, 2]);
        target.foreground = app("notepad");
        assert!(ids(&target, &bindings).is_empty());
        assert!(target.check_window().is_err());
    }

    #[test]
    fn panel_distinguishes_file_windows_from_shell_surfaces() {
        let bindings = decode_for_tests(include_str!("../../../../examples/shell-context.json"));
        let mut target = PanelTarget {
            foreground: app("explorer.exe"),
            ..Default::default()
        };
        assert_eq!(ids(&target, &bindings), [9101]);
        target.foreground.role = WindowRole::Desktop;
        assert_eq!(ids(&target, &bindings), [9102]);
        target.foreground.role = WindowRole::Taskbar;
        assert_eq!(ids(&target, &bindings), [9103]);
        target.foreground.role = WindowRole::Unknown;
        assert!(ids(&target, &bindings).is_empty());
    }
}
