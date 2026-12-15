use omnitrigger_actions::CatalogAction;

use crate::{action_packages::default_call, plugins::PluginCatalogAction, ActionSpec};

use super::{title_rank, Destination};

pub(super) struct SearchAction {
    title: String,
    provider: String,
    action: ActionSpec,
    title_key: String,
    search_key: String,
}

impl SearchAction {
    pub(super) fn from_package(action: &CatalogAction) -> Self {
        let title = &action.definition.title;
        let provider = &action.package_name;
        let keywords = format!(
            "{provider} / {title} {} {}",
            action.package_id, action.definition.id
        );
        Self::new(
            title,
            provider,
            ActionSpec::Invoke(default_call(action)),
            keywords,
        )
    }

    pub(super) fn from_plugin(action: &PluginCatalogAction) -> Self {
        let title = &action.title;
        let provider = &action.plugin_name;
        let keywords = format!(
            "{provider} {title} {} {} {}",
            action.reference.plugin_id, action.reference.action_id, action.description
        );
        Self::new(
            title,
            provider,
            ActionSpec::Plugin(action.reference.clone()),
            keywords,
        )
    }

    fn new(title: &str, provider: &str, action: ActionSpec, keywords: String) -> Self {
        Self {
            title: title.to_owned(),
            provider: provider.to_owned(),
            title_key: title.to_lowercase(),
            search_key: keywords.to_lowercase(),
            action,
        }
    }
}

pub(super) fn matching_actions(actions: &[SearchAction], query: &str) -> Vec<Destination> {
    if query.is_empty() {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let mut matches: Vec<_> = actions
        .iter()
        .filter(|action| {
            query
                .split_whitespace()
                .all(|word| action.search_key.contains(word))
        })
        .collect();
    matches.sort_by_key(|action| title_rank(&action.title_key, &query));

    // 不同包可以有一样的显示名。直接运行前要让用户能区分同名结果。
    let mut labels = std::collections::HashMap::new();
    for action in &matches {
        *labels.entry((&action.provider, &action.title)).or_insert(0) += 1;
    }
    matches
        .into_iter()
        .map(|action| Destination::RunAction {
            title: action.title.clone(),
            provider: if labels[&(&action.provider, &action.title)] > 1 {
                match &action.action {
                    ActionSpec::Invoke(call) => format!(
                        "{} · {} / {}",
                        action.provider, call.package_id, call.action_id
                    ),
                    ActionSpec::Plugin(reference) => format!(
                        "{} · {} / {}",
                        action.provider, reference.plugin_id, reference.action_id
                    ),
                    _ => action.provider.clone(),
                }
            } else {
                action.provider.clone()
            },
            action: Box::new(action.action.clone()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_search::{Results, SearchIndex};

    use omnitrigger_actions::{ActionCall, ActionDefinition};

    fn package(id: &str, title: &str) -> CatalogAction {
        CatalogAction {
            package_id: id.into(),
            package_name: "工具包".into(),
            package_version: "2.0.0".into(),
            definition: ActionDefinition {
                id: "format-json".into(),
                title: title.into(),
                version: 3,
                runtime: "script".into(),
                entry: "main.mjs".into(),
                single_instance: true,
                allow_binding_reentry: false,
            },
        }
    }

    #[test]
    fn exact_match_runs_versioned_package_and_keeps_library_filter_separate() {
        let actions = [
            SearchAction::from_package(&package("text.convert", "转换 JSON")),
            SearchAction::from_package(&package("text.json", "JSON")),
        ];
        let exact = Destination::RunAction {
            title: "JSON".into(),
            provider: "工具包".into(),
            action: Box::new(ActionSpec::Invoke(ActionCall {
                package_id: "text.json".into(),
                action_id: "format-json".into(),
                action_version: 3,
                input: serde_json::json!({}),
            })),
        };
        for query in ["JSON", "工具包 text.json"] {
            assert_eq!(matching_actions(&actions, query).first(), Some(&exact));
        }
        assert!(matching_actions(&actions, "").is_empty());
        assert!(matching_actions(&actions, "无匹配内容").is_empty());

        let index = SearchIndex {
            actions: actions.into(),
            ..SearchIndex::default()
        };
        assert!(matches!(index.results("动作：工具包 text.JSON"),
            Results::Destinations(items) if items == [exact, Destination::ActionLibraryQuery("工具包 text.JSON".into())]));
    }

    #[test]
    fn incognito_search_runs_the_same_call_as_the_installed_action() {
        let mut manifest: omnitrigger_actions::PackageManifest = serde_json::from_str(
            include_str!("../../../../examples/actions/browser-incognito/action.json"),
        )
        .unwrap();
        let call: ActionCall = serde_json::from_str(include_str!(
            "../../../../examples/actions/browser-incognito/call.json"
        ))
        .unwrap();
        let entry = CatalogAction {
            package_id: manifest.id,
            package_name: manifest.name,
            package_version: manifest.version,
            definition: manifest.actions.remove(0),
        };
        let index = SearchIndex {
            actions: vec![SearchAction::from_package(&entry)],
            ..Default::default()
        };
        for query in [
            "无痕",
            "动作: 无痕",
            "动作：浏览器无痕窗口 / 在无痕窗口打开当前标签页",
        ] {
            let Results::Destinations(items) = index.results(query) else {
                panic!("{query}")
            };
            let Destination::RunAction { action, .. } = &items[0] else {
                panic!("{items:?}")
            };
            assert_eq!(action.as_ref(), &ActionSpec::Invoke(call.clone()));
        }
    }

    #[test]
    fn plugin_parameters_and_same_named_packages_keep_their_own_identity() {
        let mut reference = crate::plugins::PluginActionRef::inspector();
        reference
            .parameters
            .insert("mode".into(), serde_json::json!("selection"));
        let plugin = PluginCatalogAction {
            reference: reference.clone(),
            plugin_name: "工具包".into(),
            title: "格式化".into(),
            description: "插件关键词".into(),
        };
        let actions = [
            SearchAction::from_package(&package("one", "格式化")),
            SearchAction::from_package(&package("two", "格式化")),
            SearchAction::from_plugin(&plugin),
        ];
        let matches = matching_actions(&actions, "格式化");
        assert_eq!(matches.len(), 3);
        assert!(
            matches!(&matches[0], Destination::RunAction { provider, .. } if provider.contains("one / format-json"))
        );
        assert!(
            matches!(&matches[1], Destination::RunAction { provider, .. } if provider.contains("two / format-json"))
        );
        assert!(
            matches!(matching_actions(&actions, "插件关键词").as_slice(),
            [Destination::RunAction { action, .. }] if action.as_ref() == &ActionSpec::Plugin(reference))
        );
    }
}
