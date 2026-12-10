//! 保留原功能前缀的有界会话；不读取时钟、系统按键状态或执行输入。
use super::{Engine, PRIMARY, PressState};
use crate::{Activation, Button, Decision, InputKind};

#[derive(Clone, Copy)]
pub(super) struct RetainedSession {
    key: Button,
    owner: usize,
    started_ms: u64,
    temporary: Option<Button>,
    used: bool,
    committed: bool,
    restored_down: bool,
}

impl Engine {
    /// 切换前台并丢弃旧窗口的缓冲。已完成键盘组合的保留前缀可等待新的末键。
    pub fn switch_foreground(&mut self) -> Decision {
        let held_prefix = self.held_retained_prefix.or_else(|| {
            self.retained
                .filter(|session| session.committed && !session.restored_down)
                .map(|session| session.key)
        });
        let decision = self.cancel();
        if self.process_name.is_some() || self.window_role != crate::WindowRole::Unknown {
            self.process_name = None;
            self.window_role = crate::WindowRole::Unknown;
            self.refresh_active_bindings();
        }
        self.held_retained_prefix = held_prefix;
        decision
    }

    /// 补全同一前台窗口的首次识别结果。调用方须已核验窗口与输入代次一致。
    pub fn resolve_foreground_context(
        &mut self,
        name: Option<&str>,
        role: crate::WindowRole,
    ) -> Result<Decision, crate::ProcessScopeError> {
        let fresh_prefix = self.retained.filter(|session| {
            self.process_name.is_none()
                && self.window_role == crate::WindowRole::Unknown
                && !session.used
                && self.pressed.get(&session.key) == Some(&PressState::Consumed)
        });
        let held_prefix = self.held_retained_prefix;
        let decision = self.set_foreground_context(name, role)?;
        self.held_retained_prefix = held_prefix.filter(|_| self.foreground_allows_triggers());
        // 让新窗口中已经按下的前缀继续等待首个末键，同时按新进程范围匹配。
        if let Some(session) = fresh_prefix
            && self.retained.is_none()
            && self.retained_starter(session.key) == Some(session.owner)
        {
            self.dedicated_leader = Some(session.key);
            self.layer_owner = Some(session.owner);
            self.pressed.insert(session.key, PressState::Consumed);
            self.retained = Some(session);
        }
        Ok(decision)
    }

    fn retained_starter(&self, button: Button) -> Option<usize> {
        self.retained_starters.iter().copied().find(|&index| {
            self.bindings[index]
                .keyboard
                .retained_prefix
                .as_ref()
                .is_some_and(|policy| policy.key == button)
                && self.conditions_match(&self.bindings[index])
        })
    }

    pub(super) fn retained_event(&mut self, event: InputKind) -> Option<Decision> {
        if let Some(prefix) = self.held_retained_prefix {
            // 旧按压仍由收尾路径消费。仅新窗口的末键可用此前缀，不能恢复旧按下。
            return match event {
                InputKind::Up(button) if button == prefix => {
                    self.held_retained_prefix = None;
                    None
                }
                InputKind::Down(button) if button == PRIMARY => {
                    self.held_retained_prefix = None;
                    None
                }
                InputKind::Down(button @ Button::Key(_)) if button != prefix => {
                    self.held_retained_action(prefix, button)
                }
                _ => None,
            };
        }
        let Some(session) = self.retained else {
            let InputKind::Down(button @ Button::Key(_)) = event else {
                return None;
            };
            if self.dedicated_leader.is_some() {
                return None;
            }
            if self
                .pressed
                .keys()
                .any(|key| matches!(key, Button::Key(0x10..=0x12 | 0xa0..=0xa5 | 0x5b | 0x5c)))
            {
                // 交给普通组合匹配；不把修饰组合中的按键计入普通输入间隔。
                return None;
            }
            let previous = self.last_keyboard_down;
            if self.enabled
                && !self.pressed.contains_key(&button)
                && let Some(owner) = self.retained_starter(button)
            {
                let policy = self.bindings[owner]
                    .keyboard
                    .retained_prefix
                    .as_ref()
                    .unwrap();
                let blocked = previous.is_some_and(|time| {
                    self.now_ms.saturating_sub(time) < u64::from(policy.quiet_ms)
                }) || (policy.block_with_primary_mouse
                    && self.pressed.contains_key(&PRIMARY));
                let replay = self.flush_pending();
                if blocked {
                    self.last_keyboard_down = Some(self.now_ms);
                    self.pressed.insert(button, PressState::Passed);
                    return Some(Decision {
                        replay,
                        ..Decision::default()
                    });
                }
                self.dedicated_leader = Some(button);
                self.layer_owner = Some(owner);
                self.pressed.insert(button, PressState::Consumed);
                self.retained = Some(RetainedSession {
                    key: button,
                    owner,
                    started_ms: self.now_ms,
                    temporary: None,
                    used: false,
                    committed: false,
                    restored_down: false,
                });
                return Some(Decision {
                    consume: true,
                    replay,
                    ..Decision::default()
                });
            }
            self.last_keyboard_down = Some(self.now_ms);
            return None;
        };
        match event {
            InputKind::Down(button @ Button::Key(_)) => Some(self.retained_down(session, button)),
            InputKind::Up(button @ Button::Key(_)) => self.retained_up(session, button),
            _ => {
                let mut replay = Vec::new();
                if event == InputKind::Down(PRIMARY) && !session.restored_down {
                    replay.push(InputKind::Down(session.key));
                    self.pressed.insert(session.key, PressState::Observed);
                    self.restore_retained_adorns(&mut replay, session.temporary);
                    let active = self.retained.as_mut().unwrap();
                    active.temporary = None;
                    active.used = true;
                    active.restored_down = true;
                }
                let mut decision = match event {
                    InputKind::Down(button) => self.down(button),
                    InputKind::Up(button) => self.up(button),
                    InputKind::Wheel { axis, delta } => self.scroll(axis, delta),
                };
                if decision.triggered.iter().any(|id| {
                    self.bindings
                        .iter()
                        .any(|binding| binding.id == *id && binding.held.contains(&session.key))
                }) && let Some(active) = self.retained.as_mut()
                {
                    active.used = true;
                }
                replay.extend(decision.replay);
                decision.replay = replay;
                Some(decision)
            }
        }
    }

    fn retained_action(&self, button: Button) -> Option<(u64, bool)> {
        self.candidates()
            .find(|binding| {
                binding.activation == Activation::Press(button)
                    && self.binding_held_matches(binding)
                    && self.conditions_match(binding)
            })
            .map(|binding| (binding.id, binding.keyboard.repeat))
    }

    fn held_retained_action(&mut self, prefix: Button, button: Button) -> Option<Decision> {
        let state = self.pressed.get(&button);
        if matches!(state, Some(PressState::Passed | PressState::Observed)) {
            self.last_keyboard_down = Some(self.now_ms);
        }
        if !matches!(state, None | Some(PressState::Consumed)) {
            return None;
        }
        let action = self.retained_starter(prefix).and_then(|_| {
            self.candidates()
                .find(|binding| {
                    binding.activation == Activation::Press(button)
                        && binding.held == [prefix]
                        && binding.keyboard.retained_prefix.is_some()
                        && self.conditions_match(binding)
                })
                .map(|binding| (binding.id, binding.keyboard.repeat))
        });
        if let Some((id, repeat)) = action
            && (state.is_none() || (repeat && self.repeat_owner.get(&button) == Some(&id)))
        {
            return Some(self.retained_hit(button, id, repeat));
        }
        if state.is_none() {
            self.last_keyboard_down = Some(self.now_ms);
        }
        None
    }

    fn record_retained_adorn(&mut self, button: Button, owner: usize) {
        if self.bindings[owner].held.contains(&button)
            && self.bindings[owner].keyboard.prefix() != Some(button)
            && !self.retained_adorn_order.contains(&button)
        {
            // 注册键码限于1..=254且不重复，预留容量足够，无Hook路径扩容。
            self.retained_adorn_order.push(button);
        }
    }

    fn restore_retained_adorns(&mut self, replay: &mut Vec<InputKind>, temporary: Option<Button>) {
        if let Some(temporary) = temporary {
            replay.push(InputKind::Down(temporary));
            self.pressed.insert(temporary, PressState::Observed);
            self.captured_presses.remove(&temporary);
        }
        for &key in &self.retained_adorn_order {
            if Some(key) != temporary
                && self.pressed.get(&key) == Some(&PressState::Consumed)
                && !self.terminal_presses.contains(&key)
            {
                replay.push(InputKind::Down(key));
                self.pressed.insert(key, PressState::Observed);
            }
        }
        self.retained_adorn_order.clear();
        self.captured_presses
            .retain(|key, _| self.pressed.get(key) != Some(&PressState::Observed));
    }

    fn retained_capture(&mut self, button: Button, owner: usize) {
        self.record_retained_adorn(button, owner);
        // 此前已经交付给应用的按下仍须交付释放，不能因为重复事件被捕获而丢掉释放。
        self.pressed.entry(button).or_insert(PressState::Consumed);
        self.captured_presses.insert(button, owner);
    }

    fn retained_hit(&mut self, button: Button, id: u64, repeat: bool) -> Decision {
        if let Some(session) = &mut self.retained {
            session.committed = true;
        }
        self.commit_pending();
        self.pressed.entry(button).or_insert(PressState::Consumed);
        self.terminal_presses.insert(button);
        if repeat {
            self.repeat_owner.insert(button, id);
        }
        Decision {
            consume: true,
            triggered: vec![id],
            ..Decision::default()
        }
    }

    fn retained_down(&mut self, session: RetainedSession, button: Button) -> Decision {
        if session.restored_down {
            // 鼠标恢复只保留引导身份；后续键盘输入不再参与层内匹配。
            let state = self.pressed.entry(button).or_insert(PressState::Passed);
            return Decision {
                consume: !matches!(*state, PressState::Passed | PressState::Observed),
                ..Decision::default()
            };
        }
        if button == session.key {
            return Decision {
                consume: true,
                ..Decision::default()
            };
        }
        let repeating = self.pressed.contains_key(&button);
        self.retained.as_mut().unwrap().used = true;
        if repeating
            && matches!(
                self.pressed.get(&button),
                Some(PressState::Passed | PressState::Observed)
            )
        {
            // 会话之前已经交付的按下不能借重复变成捕获键或恢复键。
            return Decision::default();
        }
        if repeating
            && session.temporary != Some(button)
            && self.retained_adorn_order.contains(&button)
        {
            // 已提升的附加键仍由原按压拥有，重复不能重新进入快速暂存。
            return Decision {
                consume: true,
                ..Decision::default()
            };
        }
        if repeating && session.temporary == Some(button) {
            // 纯附加键重复继续等待；兼有普通末键含义时按来源快速输入路径回退。
            return if self.retained_action(button).is_some() {
                self.retained_fallback(session, button)
            } else {
                Decision {
                    consume: true,
                    ..Decision::default()
                }
            };
        }
        if let Some(temporary) = session.temporary {
            let owner = self.captured_extension(temporary).unwrap_or(session.owner);
            self.retained_capture(temporary, owner);
            if let Some((id, repeat)) = self.retained_action(button) {
                self.retained.as_mut().unwrap().temporary = None;
                if !repeating || repeat {
                    return self.retained_hit(button, id, repeat);
                }
            } else {
                // 来源第三键未命中时恢复引导及附加键；当前第三键透传。
                return self.retained_fallback(session, button);
            }
            return Decision {
                consume: true,
                ..Decision::default()
            };
        }
        let policy = self.bindings[session.owner]
            .keyboard
            .retained_prefix
            .as_ref()
            .unwrap();
        if !session.restored_down
            && self.now_ms.saturating_sub(session.started_ms) < u64::from(policy.fast_ms)
        {
            if let Some(owner) = self.captured_extension(button) {
                self.record_retained_adorn(button, owner);
                self.pressed.entry(button).or_insert(PressState::Consumed);
                self.retained.as_mut().unwrap().temporary = Some(button);
                return Decision {
                    consume: true,
                    ..Decision::default()
                };
            }
            return self.retained_fallback(session, button);
        }
        if let Some((id, repeat)) = self.retained_action(button) {
            if !repeating || repeat {
                return self.retained_hit(button, id, repeat);
            }
            return Decision {
                consume: true,
                ..Decision::default()
            };
        }
        if let Some(owner) = self.captured_extension(button) {
            self.retained_capture(button, owner);
            return Decision {
                consume: true,
                ..Decision::default()
            };
        }
        self.retained_fallback(session, button)
    }

    fn finish_retained(&mut self) {
        self.clear_mouse_prefix_sessions();
        self.retained_adorn_order.clear();
        self.retained = None;
        self.dedicated_leader = None;
        self.layer_owner = None;
        self.captured_presses.clear();
        self.repeat_owner.clear();
        self.terminal_presses.clear();
        for state in self.pressed.values_mut() {
            if matches!(state, PressState::Consumed | PressState::PendingSuppressed) {
                *state = PressState::Draining;
            }
        }
        self.wheel = [0; 4];
        self.wheel_owner = [None; 4];
    }

    fn retained_fallback(&mut self, session: RetainedSession, button: Button) -> Decision {
        let mut replay = self.flush_pending();
        replay.push(InputKind::Down(session.key));
        self.restore_retained_adorns(&mut replay, None);
        self.finish_retained();
        self.pressed.insert(session.key, PressState::Observed);
        self.pressed.entry(button).or_insert(PressState::Passed);
        Decision {
            replay,
            ..Decision::default()
        }
    }

    fn retained_up(&mut self, session: RetainedSession, button: Button) -> Option<Decision> {
        self.retained_adorn_order.retain(|key| *key != button);
        if session.restored_down {
            if button != session.key {
                return None;
            }
            let replay = self.flush_pending();
            self.finish_retained();
            self.pressed.remove(&button);
            return Some(Decision {
                replay,
                ..Decision::default()
            });
        }
        if session.temporary == Some(button) {
            let action = self.retained_action(button);
            if action.is_none() {
                // 快速暂存键没有独立动作时恢复普通输入，避免吞掉一次快速键入。
                let mut decision = self.retained_fallback(session, button);
                self.pressed.remove(&button);
                decision.consume = true;
                decision
                    .replay
                    .extend([InputKind::Down(button), InputKind::Up(button)]);
                return Some(decision);
            }
            self.commit_pending();
            let active = self.retained.as_mut().unwrap();
            active.temporary = None;
            active.used = true;
            active.committed = true;
            let consume = !matches!(
                self.pressed.remove(&button),
                Some(PressState::Passed | PressState::Observed)
            );
            self.repeat_owner.remove(&button);
            self.terminal_presses.remove(&button);
            // 暂存键被第三键提升为捕获键后，先释放暂存键仍保留该会话的捕获资格。
            // 这项显式时序语义只属于保留原功能模式，直到引导键释放或取消时清除。
            return Some(Decision {
                consume,
                triggered: action.map(|action| action.0).into_iter().collect(),
                ..Decision::default()
            });
        }
        if button != session.key {
            return None;
        }
        let mut replay = self.flush_pending();
        let restores_tap = session.temporary.is_some()
            || (!session.used
                && self.tap_allowed[session.owner]
                && self.bindings[session.owner]
                    .keyboard
                    .tap_timeout_ms
                    .is_none_or(|ms| {
                        self.now_ms.saturating_sub(session.started_ms) <= u64::from(ms)
                    }));
        if let Some(temporary) = session.temporary {
            replay.extend([InputKind::Down(button), InputKind::Up(button)]);
            self.retained_adorn_order.retain(|key| *key != temporary);
            self.restore_retained_adorns(&mut replay, None);
            replay.push(InputKind::Down(temporary));
            self.pressed.insert(temporary, PressState::Observed);
        } else if !session.used {
            self.last_keyboard_down = Some(self.now_ms);
            let policy = &self.bindings[session.owner].keyboard;
            if self.tap_allowed[session.owner]
                && policy.tap_timeout_ms.is_none_or(|ms| {
                    self.now_ms.saturating_sub(session.started_ms) <= u64::from(ms)
                })
            {
                replay.extend([InputKind::Down(button), InputKind::Up(button)]);
            }
        }
        let consume = !session.restored_down || restores_tap;
        self.finish_retained();
        self.pressed.remove(&button);
        Some(Decision {
            consume,
            replay,
            ..Decision::default()
        })
    }
}
