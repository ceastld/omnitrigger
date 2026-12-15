//! 在独立测试进程中运行，避免复用日常配置或安装输入 Hook。
use super::*;
use crate::{settings, wheels::tests::Scratch, HitSource, StartupOptions};
use std::{fs, time::Duration};

#[test]
#[ignore = "需要交互式 Windows 桌面和 Node.js，单独运行本测试"]
fn search_dispatches_once_and_returns_focus() {
    let scratch = Scratch::new();
    let config = scratch.bindings();
    let package = crate::action_packages::root(&config).join("search-test");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("action.json"),
        r#"{
        "schema_version":1,"id":"search-test","name":"搜索测试","version":"1.0.0",
        "actions":[{"id":"run","title":"标记运行","version":1,"runtime":"node","entry":"main.mjs"}]
    }"#,
    )
    .unwrap();
    fs::write(package.join("main.mjs"), r#"
        import {appendFileSync} from 'node:fs';
        export default function main(ctx) {
            appendFileSync(new URL('./calls.log', import.meta.url), JSON.stringify(ctx.input) + '\n');
            return {ok:true};
        }
    "#).unwrap();
    settings::use_path(config).unwrap();
    let log = package.join("calls.log");
    let (send, receive) = std::sync::mpsc::channel();
    gpui::Application::new()
        .with_assets(crate::Assets)
        .run(move |cx| {
            crate::message_input::init(cx);
            let main = cx
                .open_window(Default::default(), |window, cx| {
                    let handle = gpui::Window::window_handle(&*window);
                    cx.new(|cx| {
                        Workspace::new(
                            cx,
                            StartupOptions {
                                mouse_shortcuts: None,
                                wheel_input_policy: omnitrigger_core::WheelInputPolicy::Unfiltered,
                                ui_smoke: false,
                                browser_connector_settings: false,
                                appearance_settings: false,
                                text_history_page: false,
                                text_history_target: None,
                                text_history_ui_window: None,
                                panel: false,
                                wheel: None,
                                overlay_launch_target: None,
                                wheel_editor: false,
                                listen: false,
                                test_profile: Some("搜索测试".into()),
                                test_data: true,
                            },
                            handle,
                            Err("使用系统标题栏".into()),
                        )
                    })
                })
                .unwrap();
            cx.activate(true);
            cx.spawn(async move |cx| {
                let result = exercise(main, cx).await;
                send.send(result).unwrap();
                cx.update(|app| app.quit()).unwrap();
            })
            .detach();
        });
    receive.recv().unwrap().unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "{}\n{}\n");
}

async fn exercise(main: WindowHandle<Workspace>, cx: &mut gpui::AsyncApp) -> Result<(), String> {
    for (i, query) in ["标记运行", "动作: 标记运行"].into_iter().enumerate() {
        cx.background_executor()
            .timer(Duration::from_millis(350))
            .await;
        let (search, original) = main
            .update(cx, |v, w, cx| {
                let hwnd = search_hwnd(w).unwrap();
                if !omnitrigger_windows::is_foreground_window(hwnd) {
                    return Err("测试窗口未取得前台".to_owned());
                }
                v.open_quick_search(w, cx);
                Ok((v.quick_search.unwrap(), hwnd))
            })
            .unwrap()?;
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        search
            .update(cx, |v, w, cx| {
                v.fill_query(query.to_owned(), w, cx);
                v.refresh_results(query, w, cx);
                if !omnitrigger_windows::is_foreground_window(search_hwnd(w).unwrap()) {
                    return Err("快速搜索未取得前台".to_owned());
                }
                let Results::Destinations(items) = &v.results else {
                    return Err("缺少搜索结果".to_owned());
                };
                let Some(item @ Destination::RunAction { .. }) = items.first() else {
                    return Err(format!("未找到动作 {items:?}"));
                };
                if i == 0 {
                    let mut event = KeyDownEvent {
                        keystroke: gpui::Keystroke::parse("enter").unwrap(),
                        is_held: true,
                    };
                    v.key_down(&event, w, cx);
                    event.is_held = false;
                    v.key_down(&event, w, cx);
                } else {
                    v.open_destination(item.clone(), w, cx);
                }
                Ok(())
            })
            .unwrap()?;
        let mut done = false;
        for _ in 0..200 {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            done = main
                .update(cx, |v, _, cx| {
                    v.poll_packages(cx);
                    if v.page == Page::Actions || v.pending.is_some() {
                        return Err("误打开动作库或触发器草稿".to_owned());
                    }
                    if let Some((_, message)) = &v.action_error {
                        return Err(message.clone());
                    }
                    if let Some(hit) = v.hits.front().filter(|hit| hit.source == HitSource::Search)
                    {
                        if !hit.message.contains("搜索测试 · 标记运行") {
                            return Err(hit.message.clone());
                        }
                    }
                    Ok(v.hits.len() == i + 1 && v.search_packages.is_empty())
                })
                .unwrap()?;
            if done {
                break;
            }
        }
        if !done || !omnitrigger_windows::is_foreground_window(original) {
            return Err(format!("未完成运行或焦点未交还 {query}"));
        }
    }
    Ok(())
}
