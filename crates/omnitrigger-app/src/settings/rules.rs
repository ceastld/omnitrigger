//! 从设置页编辑共享场景和应用集合。写入前统一检查绑定与轮盘的引用。

use super::*;

pub(crate) fn load_rule_definitions(path: &Path) -> Result<Definitions, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let document = parse(&text)?;
            compile_definitions(&document)?;
            Ok(Definitions {
                app_sets: document.app_sets,
                scenes: document.scenes,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Definitions::default()),
        Err(error) => Err(format!("读取应用场景失败。{error}")),
    }
}

pub(crate) fn save_rule_definitions(
    path: &Path,
    previous: &Definitions,
    previous_bindings: &[Binding],
    next: Definitions,
    check_live: impl FnOnce(&TriggerConfiguration) -> Result<(), String>,
) -> Result<TriggerConfiguration, String> {
    // 轮盘写入也先持有热键锁，因此检查与落盘时使用的是同一批引用。
    let _lock = lock_config(path, "热键")?;
    let original = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("读取原配置失败。{error}")),
    };
    let (mut document, definitions, bindings) = match original.as_deref() {
        Some(text) => {
            let snapshot = decode_with_definitions(text)?;
            (
                parse(text)?,
                snapshot.definitions,
                snapshot.configuration.bindings,
            )
        }
        None => {
            let bindings = defaults();
            (
                Settings {
                    version: CONFIG_VERSION,
                    app_sets: AppSets::new(),
                    scenes: SceneDefinitions::new(),
                    excluded_applications: Vec::new(),
                    bindings: bindings.iter().map(Into::into).collect(),
                },
                Definitions::default(),
                bindings,
            )
        }
    };
    if &definitions != previous || !same_bindings(&bindings, previous_bindings) {
        return Err("应用规则或触发器已在外部修改，请重新载入后再编辑。".into());
    }
    upgrade_binding_document(&mut document, &bindings)?;
    document.app_sets = next.app_sets;
    document.scenes = next.scenes;
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    let configuration = decode_with_definitions(&text)?.configuration;
    for wheel in &Wheels::load(path)?.wheels {
        crate::wheel_scenes::check_wheel(wheel, &configuration.scenes)
            .map_err(|error| format!("轮盘“{}”的场景无效。{error}", wheel.name))?;
    }
    check_live(&configuration)?;
    save_binding_document(path, original.as_deref(), text.as_bytes())?;
    Ok(configuration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> String {
        json!({
            "version": 24,
            "app_sets": { "editors": ["editor"] },
            "scenes": { "editing": { "process_scope": { "allow": ["@editors"] } } },
            "bindings": [{
                "id": 1,
                "held": [],
                "activation": {"kind": "press", "value": {"kind": "key", "value": 76}},
                "message": "规则测试",
                "enabled": true,
                "action": {"kind": "notification"},
                "scene": "editing"
            }]
        })
        .to_string()
    }

    #[test]
    fn saving_an_application_set_updates_bound_triggers_with_a_backup() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bindings.json");
        let original = example();
        std::fs::write(&path, &original).unwrap();
        let definitions = load_rule_definitions(&path).unwrap();
        let bindings = load_from(&path).unwrap();
        let mut modified = definitions.clone();
        modified
            .app_sets
            .insert("editors".into(), vec!["new-editor".into()]);
        let configuration =
            save_rule_definitions(&path, &definitions, &bindings, modified.clone(), |config| {
                assert_eq!(config.bindings[0].spec.process_scope.allow, ["new-editor"]);
                Ok(())
            })
            .unwrap();
        assert_eq!(load_rule_definitions(&path).unwrap(), modified);
        assert_eq!(load_from(&path).unwrap(), configuration.bindings);
        assert_eq!(
            configuration.bindings[0]
                .context
                .authored(&configuration.bindings[0].spec)
                .0,
            Some("editing")
        );
        assert_eq!(
            std::fs::read_to_string(path.with_file_name("bindings.json.v24.bak")).unwrap(),
            original
        );
    }

    #[test]
    fn rule_save_rejects_dangling_references_and_keeps_the_original_on_live_conflict() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bindings.json");
        let original = example();
        std::fs::write(&path, &original).unwrap();
        let definitions = load_rule_definitions(&path).unwrap();
        let bindings = load_from(&path).unwrap();

        let mut deleted = definitions.clone();
        deleted.scenes.clear();
        let error = save_rule_definitions(&path, &definitions, &bindings, deleted, |_| {
            panic!("失效引用不应进入运行检查")
        })
        .unwrap_err();
        assert!(error.contains("editing"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

        let mut changed = definitions.clone();
        changed
            .app_sets
            .insert("editors".into(), vec!["changed".into()]);
        let error = save_rule_definitions(&path, &definitions, &bindings, changed, |_| {
            Err("动作正在运行".into())
        })
        .unwrap_err();
        assert_eq!(error, "动作正在运行");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!path.with_file_name("bindings.json.v24.bak").exists());
    }
}
