use crate::{
    appearance, caption, card,
    message_input::MessageInput,
    settings,
    sync_client::{self, Error, Link, Pairing, Review, SyncResult},
    theme::{self, Tone},
    Workspace,
};
use gpui::{div, prelude::*, px, Context, Div, Entity, FontWeight};
use omnitrigger_sync::{ConflictChoice, ALINKO_ENDPOINT};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const PAIR_FREQUENCY: Duration = Duration::from_secs(2);
const CALLBACK_FREQUENCY: Duration = Duration::from_millis(450);
const SYNC_FREQUENCY: Duration = Duration::from_secs(30);

fn next_login_check(desktop: bool) -> Instant {
    Instant::now()
        + if desktop {
            CALLBACK_FREQUENCY
        } else {
            PAIR_FREQUENCY
        }
}

pub(super) struct AccountSyncUi {
    endpoint: Entity<MessageInput>,
    custom: bool,
    link: Option<Link>,
    pairing: Option<Arc<Pairing>>,
    review: Option<Review>,
    status: Option<(String, bool)>,
    busy: bool,
    next: Instant,
    reload: bool,
}

impl AccountSyncUi {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let (link, status) = match sync_client::current(&settings::path()) {
            Ok(link) => (link, None),
            Err(message) => (None, Some((message, true))),
        };
        let custom = link
            .as_ref()
            .is_some_and(|link| link.endpoint != ALINKO_ENDPOINT);
        let endpoint = cx.new(|cx| {
            let mut input = MessageInput::new(cx).with_character_limit(2048);
            input.set_placeholder("https://sync.example.com");
            if let Some(link) = link.as_ref().filter(|_| custom) {
                input.set_text(link.endpoint.clone(), cx);
            }
            input
        });
        Self {
            endpoint,
            custom,
            link,
            pairing: None,
            review: None,
            status,
            busy: false,
            next: Instant::now(),
            reload: false,
        }
    }

    fn fail(&mut self, error: Error) {
        if matches!(error, Error::SignedOut) {
            self.link = None;
            self.review = None;
        }
        if matches!(error, Error::PairExpired) {
            self.pairing = None;
        }
        self.status = Some((error.message().into(), true));
    }
}

impl Workspace {
    fn account_task<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        task: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(state) = &mut self.account_sync else {
            return;
        };
        if state.busy {
            return;
        }
        state.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move { task() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.account_sync {
                    state.busy = false;
                    done(this, result, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn connect_account(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.account_sync.as_ref() else {
            return;
        };
        let endpoint = if state.custom {
            state.endpoint.read(cx).text()
        } else {
            ALINKO_ENDPOINT.to_owned()
        };
        self.account_task(
            cx,
            move || {
                let pairing = sync_client::begin(&endpoint)?;
                let opened = omnitrigger_windows::open_target(pairing.url.as_str()).is_ok();
                Ok((pairing, opened))
            },
            |this, result, _| {
                let state = this.account_sync.as_mut().expect("account UI");
                match result {
                    Ok((pairing, opened)) => {
                        state.next = next_login_check(pairing.is_desktop());
                        state.pairing = Some(Arc::new(pairing));
                        state.status = (!opened).then(|| ("无法打开默认浏览器。".into(), true));
                    }
                    Err(error) => state.fail(error),
                }
            },
        );
    }

    fn open_account_login(&mut self, cx: &mut Context<Self>) {
        let Some(pairing) = self
            .account_sync
            .as_ref()
            .and_then(|state| state.pairing.clone())
        else {
            return;
        };
        self.account_task(
            cx,
            move || omnitrigger_windows::open_target(pairing.url.as_str()),
            |this, result, _| {
                let state = this.account_sync.as_mut().expect("account UI");
                state.status = result.err().map(|_| ("无法打开默认浏览器。".into(), true));
            },
        );
    }

    fn change_account_sync(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(link) = self
            .account_sync
            .as_ref()
            .and_then(|state| state.link.clone())
        else {
            return;
        };
        self.account_task(
            cx,
            move || sync_client::set_enabled(&settings::path(), &link, enabled),
            |this, result, _| {
                let state = this.account_sync.as_mut().expect("account UI");
                match result {
                    Ok(link) => {
                        state.link = Some(link);
                        state.review = None;
                        state.status = None;
                        state.next = Instant::now();
                    }
                    Err(error) => state.fail(error),
                }
            },
        );
    }

    fn disconnect_account(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self
            .account_sync
            .as_ref()
            .and_then(|state| state.link.clone())
        else {
            return;
        };
        self.account_task(
            cx,
            move || sync_client::disconnect(&settings::path(), &link),
            |this, result, _| {
                let state = this.account_sync.as_mut().expect("account UI");
                match result {
                    Ok(revoked) => {
                        state.link = None;
                        state.review = None;
                        state.status = Some(if revoked {
                            ("已退出账号。".into(), false)
                        } else {
                            ("本机已退出。服务端暂不可达，会话将到期。".into(), true)
                        });
                    }
                    Err(error) => state.fail(error),
                }
            },
        );
    }

    fn can_apply_account_sync(&self, cx: &gpui::App) -> bool {
        !self.recording
            && self.pending.is_none()
            && self.preset_edit_id.is_none()
            && !self.excluded_applications.has_edits(cx)
            && self
                .selected
                .and_then(|id| self.binding(id))
                .is_none_or(|binding| !self.has_binding_edits(binding, cx))
    }

    pub(super) fn poll_account_sync(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.account_sync.as_ref() else {
            return;
        };
        if state.busy || Instant::now() < state.next {
            return;
        }
        if state.reload {
            if self.can_apply_account_sync(cx) {
                self.reload_account_configuration(cx);
            }
            return;
        }
        if let Some(pairing) = state.pairing.clone() {
            let desktop = pairing.is_desktop();
            self.account_task(
                cx,
                move || sync_client::finish(&settings::path(), &pairing),
                move |this, result, cx| {
                    let state = this.account_sync.as_mut().expect("account UI");
                    state.next = next_login_check(desktop);
                    match result {
                        Ok(Some(link)) => {
                            state.pairing = None;
                            state.custom = link.endpoint != ALINKO_ENDPOINT;
                            state.link = Some(link);
                            state.status = None;
                            state.next = Instant::now();
                        }
                        Ok(None) => {}
                        Err(error) => {
                            if desktop {
                                if let Some(pairing) = state.pairing.take() {
                                    cx.background_executor()
                                        .spawn(async move { pairing.cancel() })
                                        .detach();
                                }
                            }
                            state.fail(error);
                        }
                    }
                },
            );
        } else if state.link.as_ref().is_some_and(|link| link.enabled)
            && state.review.is_none()
            && self.can_apply_account_sync(cx)
        {
            self.sync_account(None, cx);
        }
    }

    fn reload_account_configuration(&mut self, cx: &mut Context<Self>) {
        let result = self.reload_wheel_and_binding_snapshot(cx);
        let state = self.account_sync.as_mut().expect("account UI");
        match result {
            Ok(()) => {
                state.reload = false;
                if state.status.as_ref().is_some_and(|(_, error)| *error) {
                    state.status = None;
                }
            }
            Err(error) => {
                state.next = Instant::now() + PAIR_FREQUENCY;
                state.status = Some((error, true));
            }
        }
        cx.notify();
    }

    fn sync_account(&mut self, choice: Option<ConflictChoice>, cx: &mut Context<Self>) {
        let Some(link) = self
            .account_sync
            .as_ref()
            .and_then(|state| state.link.clone())
        else {
            return;
        };
        if !link.enabled || !self.can_apply_account_sync(cx) {
            return;
        }
        let selected = choice.and_then(|choice| {
            self.account_sync
                .as_ref()?
                .review
                .clone()
                .map(|review| (review, choice))
        });
        self.account_task(
            cx,
            move || sync_client::sync(&settings::path(), &link, selected),
            |this, report, cx| {
                if report.changes.theme {
                    match appearance::load(&settings::path()) {
                        Ok(mode) => {
                            this.theme_mode = mode;
                            this.theme_error = None;
                            this.smooth_scroll.cancel_all();
                            cx.refresh_windows();
                        }
                        Err(error) => this.theme_error = Some(error),
                    }
                }
                let state = this.account_sync.as_mut().expect("account UI");
                state.reload |= report.changes.configuration;
                match report.result {
                    Ok(SyncResult::Updated) => {
                        state.review = None;
                        state.status = Some(("同步完成。".into(), false));
                    }
                    Ok(SyncResult::Conflict(review)) => {
                        state.review = Some(review);
                        state.status = None;
                    }
                    Err(error) => state.fail(error),
                }
                state.next = Instant::now() + SYNC_FREQUENCY;
                if state.reload && this.can_apply_account_sync(cx) {
                    this.reload_account_configuration(cx);
                }
            },
        );
    }

    pub(super) fn render_account_sync(&self, cx: &mut Context<Self>) -> Option<Div> {
        let state = self.account_sync.as_ref()?;
        let available = !state.busy;
        let can_sync = available && self.can_apply_account_sync(cx);
        let body = card()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("账号与同步"),
            )
            .child(caption("同步颜色主题、全局触发器黑名单和基础触发器。"));
        let body = if let Some(link) = &state.link {
            let controls = div().flex().flex_wrap().gap(px(8.));
            let controls = if link.enabled {
                controls
                    .when(state.review.is_none(), |el| {
                        el.child(
                            theme::button("account-sync-now", "立即同步", Tone::Primary, can_sync)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.sync_account(None, cx)),
                                ),
                        )
                    })
                    .child(
                        theme::button("account-sync-pause", "暂停同步", Tone::Secondary, available)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.change_account_sync(false, cx)),
                            ),
                    )
            } else {
                controls.child(
                    theme::button("account-sync-enable", "开启同步", Tone::Primary, available)
                        .on_click(cx.listener(|this, _, _, cx| this.change_account_sync(true, cx))),
                )
            };
            let provider = if link.endpoint == ALINKO_ENDPOINT {
                "Alinko"
            } else {
                &link.endpoint
            };
            body.child(
                div()
                    .text_size(px(13.))
                    .child(format!("{provider} · {}", link.account.name)),
            )
            .child(
                controls.child(
                    theme::button("account-logout", "退出账号", Tone::Ghost, available)
                        .on_click(cx.listener(|this, _, _, cx| this.disconnect_account(cx))),
                ),
            )
            .when_some(state.review.as_ref(), |el, review| {
                el.child(caption(format!(
                    "本机与云端有 {} 处冲突。请选择冲突项采用哪一端的值。",
                    review.conflicts.len(),
                )))
                .children(review.details().map(caption))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            theme::button("sync-keep-local", "保留本机", Tone::Secondary, can_sync)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_account(Some(ConflictChoice::Local), cx)
                                })),
                        )
                        .child(
                            theme::button("sync-use-cloud", "使用云端", Tone::Secondary, can_sync)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_account(Some(ConflictChoice::Remote), cx)
                                })),
                        )
                        .child(
                            theme::button("sync-review", "重新检查", Tone::Ghost, can_sync)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.sync_account(None, cx)),
                                ),
                        ),
                )
            })
            .when(link.enabled && available && !can_sync, |el| {
                el.child(caption("完成当前录制或保存编辑后即可同步。"))
            })
        } else if let Some(pairing) = &state.pairing {
            let body = if pairing.is_desktop() {
                body.child(caption("请在本机浏览器中登录 Alinko，完成后将自动连接。"))
            } else {
                body.child(caption("请在浏览器中登录或注册，然后返回这里。"))
            };
            body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        theme::button(
                            "account-login-browser",
                            "重新打开浏览器",
                            Tone::Secondary,
                            available,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_account_login(cx))),
                    )
                    .child(
                        theme::button("account-cancel", "取消", Tone::Ghost, available).on_click(
                            cx.listener(|this, _, _, cx| {
                                let state = this.account_sync.as_mut().expect("account UI");
                                if !state.busy {
                                    if let Some(pairing) = state.pairing.take() {
                                        cx.background_executor()
                                            .spawn(async move { pairing.cancel() })
                                            .detach();
                                    }
                                    state.status = None;
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
            )
        } else {
            body.when(state.custom, |el| el.child(caption("同步服务地址")))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .when(state.custom, |el| {
                            el.child(div().min_w(px(200.)).flex_1().child(state.endpoint.clone()))
                        })
                        .child(
                            theme::button(
                                "account-connect",
                                if state.custom {
                                    "连接账号"
                                } else {
                                    "登录 Alinko"
                                },
                                Tone::Primary,
                                available,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.connect_account(cx))),
                        )
                        .child(
                            theme::button(
                                "account-provider",
                                if state.custom {
                                    "返回 Alinko"
                                } else {
                                    "使用自建服务"
                                },
                                Tone::Ghost,
                                available,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let state = this.account_sync.as_mut().expect("account UI");
                                if !state.busy {
                                    state.custom = !state.custom;
                                    state.status = None;
                                    cx.notify();
                                }
                            })),
                        ),
                )
        };
        Some(
            body.when(state.busy && state.pairing.is_none(), |el| {
                el.child(caption("正在处理…"))
            })
            .when_some(state.status.as_ref(), |el, (text, failed)| {
                el.child(
                    caption(text.clone())
                        .when(*failed, |el| el.text_color(theme::rgb(theme::DANGER))),
                )
            }),
        )
    }
}
