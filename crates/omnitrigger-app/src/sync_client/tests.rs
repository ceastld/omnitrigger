use super::*;
use crate::{execution::CommandAction, settings::TriggerConfiguration};
use omnitrigger_core::{Activation, Button, ExcludedApplications};

struct DeviceRoot(tempfile::TempDir);

impl Drop for DeviceRoot {
    fn drop(&mut self) {
        let config = self.config();
        if let Ok(Some(link)) = current(&config) {
            let _ = disconnect(&config, &link);
        }
    }
}

impl DeviceRoot {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn config(&self) -> PathBuf {
        self.0.path().join("bindings.json")
    }

    fn read(&self) -> TriggerConfiguration {
        settings::load_trigger_configuration(&self.config(), true).unwrap()
    }

    fn edit(&self, edit: impl FnOnce(&mut TriggerConfiguration)) {
        let previous = self.read();
        let mut next = self.read();
        edit(&mut next);
        settings::save_synced_configuration(
            &self.config(),
            &previous,
            &next.bindings,
            &next.excluded_applications,
        )
        .unwrap();
    }

    fn connect(&self, endpoint: &str, account: &str, operation: &str) -> Link {
        let pairing = begin(endpoint).unwrap();
        let config = self.config();
        assert_eq!(finish(&config, &pairing).unwrap(), None);
        let session = ureq::post(pairing.url.as_str())
            .send_form([
                ("account", account),
                ("password", "isolated local test credential"),
                ("operation", operation),
            ])
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap();
        assert!(session.contains("已连接"));
        let link = finish(&config, &pairing).unwrap().unwrap();
        assert!(!link.enabled);
        let raw = std::fs::read_to_string(journal_path(&config)).unwrap();
        assert!(!raw.contains(&pairing.token));
        assert_eq!(current(&config).unwrap(), Some(link.clone()));
        set_enabled(&config, &link, true).unwrap()
    }
}

fn updated(device: &DeviceRoot, link: &Link) {
    assert!(matches!(
        sync(&device.config(), link, None).result.unwrap(),
        SyncResult::Updated
    ));
}

#[test]
#[ignore = "需启动注册模式的本机同步服务和可用的 Windows 凭据管理器"]
fn two_local_profiles_sync_changes_conflicts_and_deletions() {
    let endpoint = std::env::var("OMNITRIGGER_SYNC_TEST_ENDPOINT").unwrap();
    assert!(endpoint.starts_with("http://127.0.0.1:"));
    let user = format!(
        "test-{}",
        Uuid::new_v4().simple().to_string().get(..24).unwrap()
    );
    let first = DeviceRoot::new();
    let second = DeviceRoot::new();
    let first_link = first.connect(&endpoint, &user, "register");
    let second_link = second.connect(&endpoint, &user, "login");

    appearance::save(&first.config(), appearance::Mode::Dark).unwrap();
    updated(&first, &first_link);
    updated(&second, &second_link);
    assert_eq!(
        appearance::load(&second.config()).unwrap(),
        appearance::Mode::Dark
    );
    let activation = first.read().bindings[0].spec.activation;
    let local_only = CommandAction {
        program: r"C:local-onlyprivate-action.exe".into(),
        args: Vec::new(),
        working_directory: None,
    };
    first.edit(|configuration| {
        configuration.bindings[0].message = "本机 A 的修改".into();
        let mut extra = configuration.bindings[0].clone();
        extra.spec.id = 500;
        extra.spec.activation = Activation::Press(Button::Key(0x7b));
        extra.action = settings::ActionSpec::Command(local_only.clone());
        configuration.bindings.push(extra);
    });
    second.edit(|configuration| {
        configuration.bindings[0].message = "本机 B 的修改".into();
        configuration.excluded_applications =
            ExcludedApplications::new(vec!["chat.exe".into()]).unwrap();
    });
    updated(&first, &first_link);
    let SyncResult::Conflict(review) = sync(&second.config(), &second_link, None).result.unwrap()
    else {
        panic!("应保留两端编辑");
    };
    assert!(matches!(
        review.conflicts.as_slice(),
        [Conflict::Trigger(_)]
    ));
    assert_eq!(second.read().bindings[0].message, "本机 B 的修改");
    let choice = Some((review, ConflictChoice::Remote));
    assert!(matches!(
        sync(&second.config(), &second_link, choice).result.unwrap(),
        SyncResult::Updated
    ));
    let second_config = second.read();
    assert_eq!(second_config.bindings[0].message, "本机 A 的修改");
    assert!(second_config
        .bindings
        .iter()
        .all(|binding| binding.spec.id != 500));
    updated(&first, &first_link);
    assert_eq!(first.read().excluded_applications.names(), ["chat"]);
    first.edit(|configuration| {
        configuration
            .bindings
            .retain(|binding| binding.spec.activation != activation);
    });
    updated(&first, &first_link);
    updated(&second, &second_link);
    assert!(second
        .read()
        .bindings
        .iter()
        .all(|binding| binding.spec.activation != activation));
    assert!(first
        .read()
        .bindings
        .iter()
        .any(|binding| { binding.action == settings::ActionSpec::Command(local_only.clone()) }));
    assert!(disconnect(&second.config(), &second_link).unwrap());
    assert_eq!(current(&second.config()).unwrap(), None);
    assert!(matches!(
        sync(&second.config(), &second_link, None).result,
        Err(Error::SignedOut)
    ));
}
