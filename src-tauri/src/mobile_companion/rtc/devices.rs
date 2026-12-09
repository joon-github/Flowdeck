use super::super::push::Subscription;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX_DEVICES: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub added_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<Subscription>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    devices: Vec<Device>,
}

/// Phones whose keys the person approved on this Mac. Every change is written before it is
/// reported, so a removed phone stays removed after a restart.
#[derive(Default)]
pub struct Devices {
    list: Vec<Device>,
    store: Option<PathBuf>,
}

impl Devices {
    pub fn load(file: PathBuf) -> Self {
        let list = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
            .map(|saved| {
                saved
                    .devices
                    .into_iter()
                    .filter(|device| super::protocol::public_key(&device.public_key).is_some())
                    .map(|mut device| {
                        device.push = device.push.and_then(|push| push.validate().ok());
                        device
                    })
                    .take(MAX_DEVICES)
                    .collect()
            })
            .unwrap_or_default();
        Self { list, store: Some(file) }
    }

    pub fn list(&self) -> &[Device] {
        &self.list
    }

    pub fn get(&self, id: &str) -> Option<&Device> {
        self.list.iter().find(|device| device.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn add(&mut self, device: Device) -> Result<(), String> {
        let mut next = self.list.clone();
        next.retain(|known| known.public_key != device.public_key);
        if next.len() >= MAX_DEVICES {
            return Err(format!("휴대폰은 {MAX_DEVICES}대까지 등록할 수 있습니다. 쓰지 않는 기기를 제거하세요."));
        }
        next.push(device);
        self.save(&next)?;
        self.list = next;
        Ok(())
    }

    /// Forgets the device even when the file cannot be written, and reports that failure.
    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        let before = self.list.len();
        self.list.retain(|device| device.id != id);
        if self.list.len() == before {
            return Ok(false);
        }
        self.save(&self.list).map(|()| true)
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.list.clear();
        self.save(&[])
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name: String = name.chars().filter(|char| !char.is_control()).take(40).collect();
        let name = name.trim();
        if name.is_empty() {
            return Err("기기 이름을 입력하세요.".into());
        }
        let mut next = self.list.clone();
        let device = next.iter_mut().find(|device| device.id == id).ok_or("등록된 기기를 찾을 수 없습니다.")?;
        device.name = name.to_owned();
        self.save(&next)?;
        self.list = next;
        Ok(())
    }

    pub fn seen(&mut self, id: &str, at: u64) {
        if let Some(device) = self.list.iter_mut().find(|device| device.id == id) {
            device.last_seen_at = Some(at);
        }
        if let Err(error) = self.save(&self.list) {
            tracing::warn!(%error, "mobile devices store");
        }
    }

    pub fn set_push(&mut self, id: &str, push: Option<Subscription>) -> Result<(), String> {
        let Some(device) = self.list.iter_mut().find(|device| device.id == id) else {
            return Ok(());
        };
        if device.push == push {
            return Ok(());
        }
        device.push = push;
        self.save(&self.list)
    }

    pub fn drop_push(&mut self, endpoint: &str) {
        for device in &mut self.list {
            if device.push.as_ref().is_some_and(|push| push.endpoint == endpoint) {
                device.push = None;
            }
        }
        if let Err(error) = self.save(&self.list) {
            tracing::warn!(%error, "mobile devices store");
        }
    }

    fn save(&self, list: &[Device]) -> Result<(), String> {
        let Some(file) = &self.store else {
            return Ok(());
        };
        if let Some(parent) = file.parent() {
            crate::orchestration::private_dir(parent)?;
        }
        let bytes = serde_json::to_vec(&Saved { devices: list.to_vec() }).map_err(|error| error.to_string())?;
        crate::orchestration::atomic_write(file, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobile_companion::rtc::{identity::Identity, protocol};

    pub fn device(id: &str) -> Device {
        Device {
            id: id.into(),
            name: "iPhone".into(),
            public_key: Identity::ephemeral().public().to_owned(),
            added_at: 1,
            last_seen_at: None,
            push: None,
        }
    }

    #[test]
    fn keeps_approved_devices_across_restarts_and_forgets_removed_ones() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("devices.json");
        let mut devices = Devices::load(file.clone());
        devices.add(device("a")).unwrap();
        devices.add(device("b")).unwrap();
        assert_eq!(Devices::load(file.clone()).list().len(), 2);
        assert!(devices.remove("a").unwrap());
        assert!(!devices.remove("a").unwrap());
        let restored = Devices::load(file);
        assert!(restored.get("a").is_none());
        assert!(restored.get("b").is_some());
    }

    #[test]
    fn replaces_a_device_that_paired_again_with_the_same_key_and_caps_the_list() {
        let mut devices = Devices::default();
        let first = device("a");
        let again = Device { id: "a2".into(), ..first.clone() };
        devices.add(first).unwrap();
        devices.add(again).unwrap();
        assert_eq!(devices.list().len(), 1);
        for index in 1..MAX_DEVICES {
            devices.add(device(&index.to_string())).unwrap();
        }
        assert!(devices.add(device("extra")).is_err());
    }

    #[test]
    fn renames_a_device_with_a_trimmed_name() {
        let mut devices = Devices::default();
        devices.add(device("a")).unwrap();
        devices.rename("a", "  회사 iPhone\n ").unwrap();
        assert_eq!(devices.get("a").unwrap().name, "회사 iPhone");
        assert!(devices.rename("a", "   ").is_err());
        assert!(devices.rename("missing", "x").is_err());
    }

    #[test]
    fn ignores_saved_devices_with_invalid_keys() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("devices.json");
        let mut broken = device("x");
        broken.public_key = protocol::b64u(b"nope");
        std::fs::write(&file, serde_json::to_vec(&Saved { devices: vec![broken, device("y")] }).unwrap()).unwrap();
        let devices = Devices::load(file);
        assert_eq!(devices.list().len(), 1);
        assert_eq!(devices.list()[0].id, "y");
    }
}
