//! 在输入线程的消息循环中复核可能漏掉的释放。Hook 早于系统更新异步键态，
//! 且被消费的 Down 可能从未进入系统键态，因此只检查已放行的按压。
use super::*;

const INTERVAL_MS: u64 = 250;

pub(super) struct ReleaseCheck {
    due_ms: u64,
    saw_all_up: bool,
}

impl ThreadState {
    pub(super) fn release_wait_ms(&self) -> u32 {
        self.release_check.as_ref().map_or(INFINITE, |check| {
            check.due_ms.saturating_sub(self.now_ms()).min(INTERVAL_MS) as u32
        })
    }

    fn begin_release_check(&mut self, now_ms: u64) -> Option<(usize, BTreeSet<Button>)> {
        if self.physical_held.is_empty()
            || !self.enabled
            || self.recording.is_some()
            || !self.owned_press.is_empty()
            || self.replay.busy()
            || self.replay.owned_left_active()
            || self.replay.is_fatal()
        {
            self.release_check = None;
            return None;
        }
        let check = self.release_check.get_or_insert(ReleaseCheck {
            due_ms: now_ms.saturating_add(INTERVAL_MS),
            saw_all_up: false,
        });
        if now_ms < check.due_ms {
            return None;
        }
        Some((self.foreground, self.physical_held.clone()))
    }

    fn finish_release_check(&mut self, now_ms: u64, held: &BTreeSet<Button>, all_up: bool) {
        // 采样期间若重入，按下、重复、释放、滚轮及切窗均已使本轮作废。
        let Some(check) = self.release_check.as_mut() else {
            return;
        };
        check.due_ms = now_ms.saturating_add(INTERVAL_MS);
        let confirmed = check.saw_all_up && all_up;
        check.saw_all_up = all_up;
        if !confirmed || !self.with_engine(|engine| engine.recover_released_buttons(held)) {
            return;
        }
        // 仅修正本地交付账本，不向当前窗口发送任何输入。
        for &button in held {
            self.replay
                .passed(InputKind::Up(button), &self.key_metadata);
        }
        self.physical_held.clear();
        self.release_check = None;
        self.counters.recovered_buttons = self
            .counters
            .recovered_buttons
            .saturating_add(held.len() as u64);
    }
}

fn virtual_key(button: Button) -> Option<i32> {
    match button {
        Button::Key(key @ 0x08..=0xfe) => Some(i32::from(key)),
        Button::Key(_) => None,
        Button::Mouse(MouseButton::Left) => Some(0x01),
        Button::Mouse(MouseButton::Right) => Some(0x02),
        Button::Mouse(MouseButton::Middle) => Some(0x04),
        Button::Mouse(MouseButton::X1) => Some(0x05),
        Button::Mouse(MouseButton::X2) => Some(0x06),
    }
}

pub(super) fn poll() {
    let probe = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let state = slot.as_mut()?;
        state.begin_release_check(state.now_ms())
    });
    let Some((foreground, held)) = probe else {
        return;
    };
    // 零值也可能表示桌面不可访问。前台不稳定或不能读取输入桌面时放弃本次样本。
    // 所有原生查询均在 Hook 和 STATE 借用之外进行。
    let all_up = foreground != 0
        && screen_context::cursor_position().is_ok()
        && held.iter().all(|&button| {
            virtual_key(button).is_some_and(|vk| unsafe { GetAsyncKeyState(vk) } >= 0)
        })
        && unsafe { GetForegroundWindow() }.0 as usize == foreground;
    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.finish_release_check(state.now_ms(), &held, all_up);
        }
    });
}

#[cfg(test)]
impl ThreadState {
    pub(super) fn sample_release_for_test(&mut self, now_ms: u64, all_up: bool) -> bool {
        let Some((_, held)) = self.begin_release_check(now_ms) else {
            return false;
        };
        self.finish_release_check(now_ms, &held, all_up);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESC: Button = Button::Key(0x1b);

    #[test]
    #[ignore = "需要前台窗口稳定、Esc 已松开的交互桌面，只在测试状态中构造残留"]
    fn desktop_poll_clears_a_simulated_missed_release_without_injection() {
        let (events, _) = mpsc::sync_channel(EVENT_CAPACITY);
        let mut state = ThreadState::new(events);
        let kind = InputKind::Down(ESC);
        let outcome = state.input_at(Some(kind), None, None, 0);
        assert!(!state.queue_outcome(outcome, Some(kind)));
        install_input_state(state);
        poll();
        for expected in [0, 1] {
            thread::sleep(Duration::from_millis(INTERVAL_MS + 20));
            poll();
            STATE.with(|slot| {
                let slot = slot.borrow();
                let state = slot.as_ref().unwrap();
                assert_eq!(state.counters.recovered_buttons, expected);
                assert_eq!(state.physical_held.is_empty(), expected == 1);
                assert!(!state.replay.busy());
            });
        }
        clear_input_state();
    }

    fn with_escape() -> ThreadState {
        let (events, _) = mpsc::sync_channel(EVENT_CAPACITY);
        let mut state = ThreadState::new(events);
        state.test_foreground = Some(foreground_context::Identity { hwnd: 1, pid: 1 });
        let kind = InputKind::Down(ESC);
        let result = state.input_at(Some(kind), None, None, 0);
        assert!(!state.queue_outcome(result, Some(kind)));
        assert!(!state.sample_release_for_test(0, true));
        state
    }

    #[test]
    fn requires_two_spaced_samples_and_resets_on_a_held_or_unavailable_sample() {
        let mut state = with_escape();
        assert!(!state.sample_release_for_test(249, true));
        assert!(state.sample_release_for_test(250, true));
        assert!(!state.sample_release_for_test(499, true));
        assert!(state.sample_release_for_test(500, false));
        assert!(state.sample_release_for_test(750, true));
        assert_eq!(state.diagnostics().held, [ESC]);
        assert!(state.sample_release_for_test(1000, true));
        assert!(state.diagnostics().held.is_empty());
        assert_eq!(state.release_wait_ms(), INFINITE);
        assert!(!state.sample_release_for_test(2000, true));
        assert_eq!(state.diagnostics().recovered_buttons, 1);
        let late_up = state.input_at(Some(InputKind::Up(ESC)), None, None, 2001);
        assert!(!late_up.consume && late_up.replay.is_empty());
    }

    #[test]
    fn repeat_or_focus_change_during_probe_invalidates_the_sample() {
        for repeat in [true, false] {
            let mut state = with_escape();
            assert!(state.sample_release_for_test(250, true));
            let (_, held) = state.begin_release_check(500).unwrap();
            if repeat {
                state.input_at(Some(InputKind::Down(ESC)), None, None, 500);
            } else {
                state.update_foreground(2);
            }
            state.finish_release_check(501, &held, true);
            assert_eq!(state.diagnostics().held, [ESC]);
            assert!(!state.sample_release_for_test(501, true));
            assert!(state.sample_release_for_test(751, true));
            assert_eq!(state.diagnostics().recovered_buttons, 0);
        }
    }

    #[test]
    fn no_samples_while_recording_paused_or_waiting_for_an_owned_release() {
        let mut state = with_escape();
        state.command(BackendCommand::StartRecording);
        assert!(!state.sample_release_for_test(500, true));
        state.command(BackendCommand::CancelRecording);
        state.command(BackendCommand::SetEnabled(false));
        assert!(!state.sample_release_for_test(1000, true));
        state.command(BackendCommand::SetEnabled(true));
        state.owned_press.insert(ESC);
        assert!(!state.sample_release_for_test(1500, true));
        assert!(!state.sample_release_for_test(2000, true));
        assert_eq!(state.diagnostics().owned, [ESC]);
        assert_eq!(state.diagnostics().held, [ESC]);
        assert_eq!(state.release_wait_ms(), INFINITE);
    }
}
