use crate::appearance_ui::SettingsSection;

fn keywords(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::AccountSync => "账号 同步 登录 注册 云端 Alinko account sync login",
        SettingsSection::LoginStartup => {
            "开机启动 登录启动 自启动 系统托盘 autostart startup login"
        }
        SettingsSection::ExcludedApplications => {
            "全局排除 黑名单 应用排除 停用触发器 blocked apps exclusions blacklist"
        }
        SettingsSection::ApplicationRules => {
            "规则 场景 应用集合 进程 白名单 scene application rules"
        }
        SettingsSection::Theme => "外观 浅色 深色 跟随系统 theme appearance light dark",
        SettingsSection::Backup => "导入 导出 恢复 还原 zip backup restore export import",
        SettingsSection::Profiles => "配置档 测试副本 测试档 本机测试 test profile",
        SettingsSection::Updates => "版本 检查更新 升级 update version upgrade",
    }
}

pub(super) fn matching_settings(sections: &[SettingsSection], query: &str) -> Vec<SettingsSection> {
    let query = query.to_lowercase();
    let mut results: Vec<_> = sections
        .iter()
        .copied()
        .filter(|section| {
            query
                .split_whitespace()
                .all(|word| section.title().contains(word) || keywords(*section).contains(word))
        })
        .collect();
    results.sort_by_key(|section| super::title_rank(section.title(), &query));
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_search::{Destination, Results, SearchIndex};

    #[test]
    fn finds_settings_by_labels_and_matches_the_available_controls() {
        let visible: Vec<_> = SettingsSection::ALL
            .into_iter()
            .filter(|section| section.available(true, true))
            .collect();
        assert_eq!(
            matching_settings(&visible, "深色"),
            [SettingsSection::Theme]
        );
        assert_eq!(
            matching_settings(&visible, "配置备份"),
            [SettingsSection::Backup]
        );
        assert_eq!(
            matching_settings(&visible, "TEST PROFILE"),
            [SettingsSection::Profiles]
        );
        assert_eq!(
            matching_settings(&visible, "全局排除"),
            [SettingsSection::ExcludedApplications]
        );
        assert!(matching_settings(&visible, "更新").is_empty());
        assert!(matching_settings(&visible, "开机自启").is_empty());
        assert_eq!(
            matching_settings(&SettingsSection::ALL, "登录启动"),
            [SettingsSection::LoginStartup]
        );
        assert_eq!(
            matching_settings(&SettingsSection::ALL, "更新"),
            [SettingsSection::Updates]
        );
        let index = SearchIndex {
            settings: visible,
            ..SearchIndex::default()
        };
        for query in ["主题", "设置：深色", "settings: theme"] {
            let results = index.results(query);
            assert!(
                matches!(results, Results::Destinations(items) if items == [Destination::SettingsSection(SettingsSection::Theme)]),
                "{query}"
            );
        }
    }
}
