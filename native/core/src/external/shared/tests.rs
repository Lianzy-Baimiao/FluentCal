use super::*;
use crate::cloud::engine::{self, Mode, SyncState};
use crate::external::{self, tests::{change, document, with_provider, Calendar}, Choice, Direction};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Barrier, Mutex};

#[derive(Default)]
struct File {
    bytes: Vec<u8>,
    rev: Option<Rev>,
    writes: usize,
    fail_write: Option<usize>,
    ignore_conditions: bool,
}

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<File>>);

impl Remote for Memory {
    fn check(&mut self) -> Result<()> { Ok(()) }

    fn fetch(&mut self, known: Option<&Rev>) -> Result<Fetched> {
        let file = self.0.lock().unwrap();
        let Some(rev) = &file.rev else { return Ok(Fetched::Missing) };
        if known == Some(rev) { return Ok(Fetched::NotModified); }
        Ok(Fetched::File(file.bytes.clone(), rev.clone()))
    }

    fn put(&mut self, bytes: &[u8], base: Option<&Rev>) -> Result<Rev> {
        let mut file = self.0.lock().unwrap();
        if !file.ignore_conditions && file.rev.as_ref() != base { return Err(SyncError::conflict()); }
        if file.fail_write == Some(file.writes + 1) {
            file.fail_write = None;
            return Err(SyncError::new(ErrKind::Network, "offline"));
        }
        file.writes += 1;
        file.bytes = bytes.to_vec();
        let rev = Rev { etag: Some(format!("\"{}\"", file.writes)), sha: None };
        file.rev = Some(rev.clone());
        Ok(rev)
    }
}

struct Devices {
    id: String,
    channel: String,
    code: String,
    records: Memory,
    data: Memory,
}

impl Devices {
    fn merge(&self, store: &Store) -> Result<()> {
        engine::cycle(store, &mut self.data.clone(), &mut SyncState::default(), Mode::Normal)?;
        Ok(())
    }

    fn run(&self, store: &Store, request: Request, before: impl FnOnce()) -> Result<Report> {
        let mut account = vault::load(&store.dir, &self.id)?;
        let mut remote = self.records.clone();
        let mut journal = Journal::new(&mut remote, &self.channel, &self.code)?;
        let barrier = std::cell::Cell::new(Some(before));
        journal.round(&store.dir, &mut account, store, request, &|_| {}, || {
            self.merge(store)?;
            if let Some(wait) = barrier.take() { wait(); }
            Ok(())
        })
    }

    fn sync(&self, store: &Store) -> Result<Report> {
        self.run(store, Request::Sync(None), || {})
    }
}

fn paired(direction: Direction, test: impl FnOnce(&Devices, &Store, &Store, &Mutex<Calendar>)) {
    with_provider(Provider::CalDav, |home, id, calendar| {
        calendar.lock().unwrap().items.clear();
        let work = Store::open(std::env::temp_dir().join(format!("fluentcal-shared-{id}"))).unwrap();
        for store in [home, &work] {
            store.patch_settings(&json!({"sync":{"enabled":true,"provider":"github","github":{"repo":"test/private"}}}));
        }
        let devices = Devices { id: id.into(), channel: tasks::uid(), code: URL_SAFE_NO_PAD.encode([7; 32]),
            records: Memory::default(), data: Memory::default() };
        let mut account = vault::load(&home.dir, id).unwrap();
        account.info.channel = Some(devices.channel.clone());
        account.info.policy.direction = direction;
        account.info.options.notes = true;
        account.membership = Some(Membership { code: devices.code.clone(), location: location(home).unwrap().1, revision: 1, in_flight: None });
        vault::save(&home.dir, &account).unwrap();
        profiles::publish(home, &[account.info.clone()]);
        home.put("tasks", document()["tasks"].as_object().unwrap());
        devices.merge(home).unwrap();
        devices.merge(&work).unwrap();
        let mut remote = devices.records.clone();
        Journal::new(&mut remote, &devices.channel, &devices.code).unwrap().start(&account).unwrap();
        let input = Join { id: id.into(), code: devices.code.clone(), login: "work-user".into(),
            secret: "work-only".into(), address: account.calendar.clone() };
        join_calendar(&work.dir, &work, input, |_| panic!("unexpected browser"), &mut remote, &devices.channel, || devices.merge(&work)).unwrap();
        assert!(vault::load(&work.dir, id).unwrap().info.joined);
        assert!(external::sync(&work.dir, id, &work, Request::Sync(None)).is_err());
        assert!(code(&work.dir, id).is_err());
        assert!(code(&home.dir, id).unwrap() == devices.code);
        test(&devices, home, &work, calendar);
        assert!(work.flush());
        std::fs::remove_dir_all(&work.dir).unwrap();
    });
}

#[test]
fn google_ledger_keeps_the_calendar_and_links_but_excludes_device_credentials() {
    let mut saved = external::tests::account();
    saved.info.provider = Provider::Google;
    saved.google_sync_token = Some("local-only-cursor".into());
    saved.refresh = "local-only-refresh".into();
    saved.links.insert("key".into(), Link { original_uid: "phone1".into(), remote: "phone1".into(), ..Default::default() });
    let ledger = Ledger::from_account(&saved, 2).unwrap();
    let wire = serde_json::to_string(&ledger).unwrap();
    assert!(!wire.contains("local-only") && !wire.contains(&saved.secret));
    assert!(ledger.links == saved.links);
    assert_eq!(ledger.calendar, saved.calendar);
}

#[test]
fn one_calendar_survives_handoff_and_requires_confirmation_for_one_deletion() {
    paired(Direction::Upload, |devices, home, work, calendar| {
        assert_eq!(devices.sync(home).unwrap().written, 1);
        assert_eq!(devices.sync(work).unwrap().written, 0);
        assert_eq!(devices.records.0.lock().unwrap().writes, 3);
        change(work, "task", "updated at work");
        assert_eq!(devices.sync(work).unwrap().written, 1);
        assert_eq!(devices.sync(home).unwrap().written, 0);
        let first = vault::load(&home.dir, &devices.id).unwrap();
        let second = vault::load(&work.dir, &devices.id).unwrap();
        assert_ne!(first.secret, second.secret);
        assert!(first.links == second.links);
        let ledger = serde_json::to_string(&Ledger::from_account(&first, 1).unwrap()).unwrap();
        for private in [&first.secret, &second.secret, &devices.code, "updated at work", "private"] {
            assert!(!ledger.contains(private));
        }
        let bytes = devices.records.0.lock().unwrap().bytes.clone();
        assert!(!String::from_utf8_lossy(&bytes).contains(&first.calendar));
        assert_eq!(home.snapshot()["tasks"]["task"]["title"], "updated at work");
        home.put("tasks", &Map::from_iter([("task".into(), Value::Null)]));
        let (count, proof) = devices.sync(home).unwrap().review.unwrap();
        assert_eq!(count, 1);
        assert_eq!(devices.records.0.lock().unwrap().writes, 5);
        assert_eq!(calendar.lock().unwrap().items.len(), 1);
        assert_eq!(devices.run(home, Request::Sync(Some(proof)), || {}).unwrap().deleted, 1);
        assert_eq!(devices.sync(work).unwrap().written, 0);
        let mailbox = calendar.lock().unwrap();
        assert!(mailbox.items.is_empty());
        assert_eq!(mailbox.writes.len(), 3);
        assert!(mailbox.writes.iter().all(|path| path == &mailbox.writes[0]));
    });
}

#[test]
fn simultaneous_writers_only_create_the_event_once() {
    paired(Direction::Upload, |devices, home, work, calendar| {
        let barrier = Barrier::new(2);
        let write = |store: &Store| devices.run(store, Request::Sync(None), || { barrier.wait(); });
        let results = std::thread::scope(|scope| {
            let first = scope.spawn(|| write(home));
            let second = scope.spawn(|| write(work));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_eq!(results.iter().filter(|result| matches!(result, Ok(report) if report.written == 1)).count(), 1);
        assert_eq!(results.iter().filter(|result| matches!(result, Err(error) if error.kind == ErrKind::Conflict)).count(), 1);
        for store in [home, work] {
            assert!(vault::load(&store.dir, &devices.id).unwrap().membership.unwrap().in_flight.is_none());
            assert_eq!(devices.sync(store).unwrap().written, 0);
        }
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        assert_eq!(devices.records.0.lock().unwrap().writes, 3);
    });
}

#[test]
fn interrupted_commit_blocks_the_other_pc_until_the_writer_recovers() {
    paired(Direction::Upload, |devices, home, work, calendar| {
        devices.records.0.lock().unwrap().fail_write = Some(3);
        assert!(matches!(devices.sync(work), Err(error) if error.kind == ErrKind::Network));
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        assert!(external::disconnect(&work.dir, &devices.id).is_err());
        assert!(matches!(devices.sync(home), Err(error) if error.kind == ErrKind::Conflict));
        assert!(devices.sync(work).unwrap().more);
        assert_eq!(devices.sync(home).unwrap().written, 0);
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        external::disconnect(&work.dir, &devices.id).unwrap();
        assert!(vault::list(&work.dir).unwrap().is_empty());
        assert_eq!(vault::load(&home.dir, &devices.id).unwrap().linked_count(), 1);
    });
}

#[test]
fn two_way_handoff_preserves_mailbox_edits_and_detects_overlapping_changes() {
    paired(Direction::Both, |devices, home, work, calendar| {
        assert_eq!(devices.sync(home).unwrap().written, 1);
        let update = |title: &str, version: &str| {
            let mut mailbox = calendar.lock().unwrap();
            let path = mailbox.writes[0].clone();
            let text = String::from_utf8(mailbox.items[&path].1.clone()).unwrap();
            let body = text.lines().map(|line| if line.starts_with("SUMMARY:") { format!("SUMMARY:{title}") } else { line.to_owned() }).collect::<Vec<_>>().join("\r\n");
            mailbox.set(&path, version, &body);
        };
        update("mailbox edit", "two");
        assert_eq!(devices.sync(work).unwrap().downloaded, 1);
        assert_eq!(devices.sync(home).unwrap().written, 0);
        assert_eq!(home.snapshot()["tasks"]["task"]["title"], "mailbox edit");
        update("mailbox revision", "three");
        change(home, "task", "local revision");
        let proof = devices.sync(home).unwrap().collision.unwrap().proof;
        assert_eq!(devices.sync(work).unwrap().conflicts, 1);
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        assert_eq!(devices.run(home, Request::Resolve(proof, Choice::Mailbox), || {}).unwrap().downloaded, 1);
        assert_eq!(devices.sync(work).unwrap().written, 0);
        assert_eq!(work.snapshot()["tasks"]["task"]["title"], "mailbox revision");
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
    });
}

#[test]
fn invalid_pairing_rollback_closed_records_and_unsafe_storage_never_write_mail() {
    paired(Direction::Upload, |devices, home, work, calendar| {
        let mut remote = devices.records.clone();
        let wrong = URL_SAFE_NO_PAD.encode([8; 32]);
        assert!(Journal::new(&mut remote, &devices.channel, &wrong).unwrap().read().is_err());
        assert!(Journal::new(&mut remote, &tasks::uid(), &devices.code).unwrap().read().is_err());
        let account = vault::load(&home.dir, &devices.id).unwrap();
        let mut unsafe_storage = Memory::default();
        unsafe_storage.0.lock().unwrap().ignore_conditions = true;
        assert!(Journal::new(&mut unsafe_storage, &devices.channel, &devices.code).unwrap().start(&account).is_err());
        let mut journal = Journal::new(&mut remote, &devices.channel, &devices.code).unwrap();
        assert!(journal.start(&account).is_err());
        let (mut ledger, rev) = journal.read().unwrap();
        ledger.timezone = "different zone".into();
        assert!(ledger.validate(&account).is_err());
        ledger.timezone = timezone().unwrap();
        ledger.closed = true;
        journal.write(&ledger, Some(&rev)).unwrap();
        assert!(devices.sync(home).is_err());
        ledger.closed = false;
        let (_, closed) = journal.read().unwrap();
        journal.write(&ledger, Some(&closed)).unwrap();
        let mut newer = account;
        newer.membership.as_mut().unwrap().revision = 2;
        vault::save(&home.dir, &newer).unwrap();
        assert!(devices.sync(home).is_err());
        work.patch_settings(&json!({"sync":{"provider":"folder"}}));
        assert!(devices.sync(work).is_err());
        devices.records.0.lock().unwrap().bytes[18] ^= 1;
        assert!(journal.read().is_err());
        assert!(calendar.lock().unwrap().writes.is_empty());
    });
}
