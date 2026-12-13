use super::{Options, Policy, Provider, Summary};
use crate::{cloud, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const COLLECTION: &str = "calendarProfiles";
const INTERVAL: &str = "uploadSeconds";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub provider: Provider,
    pub device: String,
    pub options: Options,
    pub policy: Policy,
    pub enabled: bool,
    pub configure_first: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

impl Profile {
    fn local(info: &Summary) -> Self {
        Self {
            provider: info.provider, device: cloud::device_name(), options: info.options.clone(),
            policy: info.policy.clone(), enabled: info.channel.is_some() || info.enabled, configure_first: info.configure_first, channel: info.channel.clone(),
        }
    }
}

fn interval(value: &Value) -> Option<u64> {
    value.as_u64().filter(|&seconds| matches!(seconds, 10 | 30 | 60 | 300))
}

pub fn upload_seconds(store: &Store) -> u64 {
    interval(&store.inner.lock().unwrap().doc[COLLECTION][INTERVAL]).unwrap_or(10)
}

pub fn set_upload_seconds(store: &Store, seconds: u64) {
    let value = Value::from(seconds);
    if interval(&value).is_some() && seconds != upload_seconds(store) {
        store.put(COLLECTION, &Map::from_iter([(INTERVAL.into(), value)]));
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
    })
}

fn parse(id: &str, value: &Value) -> Option<Profile> {
    if !valid_id(id) { return None; }
    let profile: Profile = serde_json::from_value(value.clone()).ok()?;
    if profile.device.is_empty() || profile.device.len() > 255 || profile.device.chars().any(char::is_control)
        || profile.channel.as_ref().is_some_and(|channel| !valid_id(channel))
        || !matches!(profile.policy.minutes, 5 | 15 | 30) { return None; }
    Some(profile)
}

pub(crate) fn shared_values(values: &Value) -> Value {
    Value::Object(values.as_object().into_iter().flatten().filter_map(|(id, value)| {
        let clean = if id == INTERVAL { Value::from(interval(value)?) }
            else { serde_json::to_value(parse(id, value)?).ok()? };
        Some((id.clone(), clean))
    }).collect())
}

pub(crate) fn shared_stamps(stamps: &mut Value) {
    if let Some(entries) = stamps.as_object_mut() {
        entries.retain(|id, stamp| (id == INTERVAL || valid_id(id)) && stamp.is_u64());
    }
}

pub fn other_devices(store: &Store, accounts: &[Summary]) -> Vec<(String, Profile)> {
    let current = store.inner.lock().unwrap();
    current.doc[COLLECTION].as_object().into_iter().flatten().filter_map(|(id, value)| {
        if accounts.iter().any(|info| info.id == *id) { return None; }
        Some((id.clone(), parse(id, value)?))
    }).collect()
}

pub fn get(store: &Store, id: &str) -> Option<Profile> {
    parse(id, &store.inner.lock().unwrap().doc[COLLECTION][id])
}

pub fn publish(store: &Store, accounts: &[Summary]) {
    let mut updates = Map::new();
    {
        let current = store.inner.lock().unwrap();
        for info in accounts.iter().filter(|info| !info.joined) {
            let Ok(value) = serde_json::to_value(Profile::local(info)) else { continue };
            if current.doc[COLLECTION][&info.id] != value {
                updates.insert(info.id.clone(), value);
            }
        }
    }
    if !updates.is_empty() { store.put(COLLECTION, &updates); }
}

pub fn forget(store: &Store, id: &str) {
    if store.inner.lock().unwrap().doc[COLLECTION].get(id).is_some() {
        store.put(COLLECTION, &Map::from_iter([(id.to_owned(), Value::Null)]));
    }
}
