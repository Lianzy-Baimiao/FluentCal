use super::{apply, conflict, digest, events::{self, Event, Plan}, ical::Entry, Account, Choice, Collision, Direction, Link, Policy, Provider, Remote, Report, Request, Result};
use crate::{cloud::{ErrKind, SyncError}, date, i18n::tr, model::Task, store::Store, tasks::{self, Doc}};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) trait Reader: Remote {
    fn scan(&self, account: &Account) -> Result<Inventory>;
}

pub(super) struct Resource {
    url: String,
    etag: String,
    entry: Option<Entry>,
}

#[derive(Default)]
pub(super) struct Inventory {
    pub google_sync_token: Option<String>,
    pub google_full_scan: bool,
    pub entries: BTreeMap<String, Resource>,
    pub blocked: BTreeSet<String>,
    pub skipped: usize,
}

impl Inventory {
    pub fn insert(&mut self, uid: String, url: &str, etag: &str, entry: Option<Entry>) -> Result<()> {
        let resource = Resource { url: url.into(), etag: etag.into(), entry };
        if self.entries.insert(uid, resource).is_some() { return Err(conflict()); }
        Ok(())
    }

    fn proof(&self, account: &Account, policy: &Policy, doc: &Value, plan: &Plan) -> String {
        let versions: Vec<_> = self.entries.iter().map(|(uid, item)| (uid, &item.url, &item.etag)).collect();
        digest(&serde_json::to_vec(&(&account.info.id, &account.links, &account.info.options, policy, versions, &self.blocked,
            self.skipped, &doc["tasks"], &doc["groups"], &doc["meta"]["tasks"], &plan.writes, &plan.removals, &plan.paused)).unwrap())
    }
}

fn changed() -> SyncError {
    SyncError::new(ErrKind::Conflict, tr("同步期间数据有变化，请重新检查"))
}

fn save_failed() -> SyncError {
    SyncError::config(tr("本机数据异常，外部同步已暂停。请检查数据并重启应用。"))
}

fn describe(task: &Task) -> String {
    format!("{} {} {}", task.start, task.time.as_deref().unwrap_or_default(), task.title.chars().take(64).collect::<String>())
}

pub(super) fn recover_uploads(account: &mut Account, plan: &mut Plan, report: &mut Report, mut inventory: Inventory) -> Result<()> {
    for (key, link) in account.links.iter_mut().filter(|(_, link)| link.pending) {
        if plan.paused.contains(key) { continue; }
        let event = plan.writes.remove(key);
        plan.removals.remove(key);
        if let (Some(event), Some(resource)) = (event, inventory.entries.remove(&link.calendar_uid())) {
            if let Some(entry) = resource.entry {
                if entry.matches(&event, &account.info.options)? {
                    link.remote = resource.url;
                    link.etag = resource.etag;
                    link.accept(&event);
                    continue;
                }
            }
        }
        report.conflicts += 1;
    }
    plan.review &= !plan.removals.is_empty();
    Ok(())
}

struct Changes {
    doc: Doc,
    items: Map<String, Value>,
    remove_here: BTreeSet<String>,
    resolved_here: BTreeSet<String>,
    resolved_there: BTreeSet<String>,
    plan: Plan,
    report: Report,
}

impl Changes {
    fn put(&mut self, mut task: Task) {
        task.updated_at = date::now_ms();
        self.items.insert(task.id.clone(), task.to_value());
        self.doc.tasks.insert(task.id.clone(), task);
        self.report.downloaded += 1;
    }

    fn import(&mut self, account: &mut Account, resource: Resource, entry: &Entry, before: &Value) -> Result<()> {
        let source = digest(account.info.id.as_bytes());
        let hex = digest(format!("{source}:{}", entry.uid).as_bytes());
        let id = format!("{}-{}-4{}-8{}-{}", &hex[..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..32]);
        let key = events::key(&id, "");
        let target = &account.info.policy.target;
        let mut task = Task { group_id: (!target.is_empty()).then(|| target.clone()), reminders: Some(Vec::new()), auto_postpone: Some(false), ..Task::default() };
        task.extra.insert("calendarSource".into(), Value::String(source.clone()));
        entry.update(&mut task, &account.info.options, None);
        task = tasks::make_task(&self.doc, task, None, date::now_ms());
        task.id = id.clone();
        let event = Event::single(&task, &account.info.options)?;
        if let Some(existing) = self.doc.tasks.get(&id) {
            self.plan.writes.remove(&key);
            if existing.extra.get("calendarSource").and_then(Value::as_str) != Some(&source) || existing.repeat.is_some() || existing.flex.is_some()
                || Event::single(existing, &account.info.options)?.signature() != event.signature() {
                self.report.skipped += 1;
                return Ok(());
            }
        } else if before["meta"]["tasks"].get(&id).is_some() {
            self.report.skipped += 1;
            return Ok(());
        } else {
            self.put(task);
        }
        let mut link = Link { task: id, original_uid: entry.uid.clone(), remote: resource.url, etag: resource.etag, ..Link::default() };
        link.accept(&event);
        account.links.insert(key, link);
        Ok(())
    }

    fn collide(&mut self, request: &Request, proof: String, local: Option<&Task>, mailbox: Option<&Task>, upload: bool) -> Option<Choice> {
        let can_duplicate = local.is_some() && mailbox.is_some();
        if let Request::Resolve(token, choice) = request {
            if token == &proof && match choice { Choice::Local => upload, Choice::Both => can_duplicate, Choice::Mailbox => true } { return Some(*choice); }
        }
        self.report.conflicts += 1;
        self.report.collision.get_or_insert_with(|| {
            let notes = local.zip(mailbox).is_some_and(|(left, right)| left.notes != right.notes);
            let summary = |task: &Task| {
                let mut text = describe(task);
                if notes {
                    text.push_str(&crate::i18n::trf("（备注 {0} 字）", &[task.notes.as_deref().unwrap_or_default().chars().count().to_string()]));
                }
                text
            };
            Collision { proof, local: local.map(summary).unwrap_or_else(|| tr("已删除日程").into()),
                mailbox: mailbox.map(summary).unwrap_or_else(|| tr("已删除日程").into()), can_duplicate, can_upload: upload }
        });
        None
    }

    fn compare(&mut self, account: &mut Account, mut inventory: Inventory, before: &Value, request: &Request) -> Result<()> {
        let policy = &account.info.policy;
        let upload = policy.direction == Direction::Both;
        let options = &account.info.options;
        self.report.skipped += inventory.skipped;
        let mut forgotten = Vec::new();
        for (key, link) in &mut account.links {
            let uid = link.calendar_uid();
            let remote = inventory.entries.remove(&uid);
            if self.plan.paused.contains(key) {
                // Consume the UID without importing a second task. Replay changed Google entries on resume.
                if remote.as_ref().is_none_or(|item| item.etag != link.etag) { self.report.skipped += 1; }
                continue;
            }
            let mut write = self.plan.writes.remove(key);
            let removing = self.plan.removals.remove(key);
            if inventory.blocked.contains(&uid) { self.report.skipped += 1; continue; }
            if !link.occurrence.is_empty() {
                if link.pending {
                    if let (Some(resource), Some(event)) = (&remote, &write) {
                        if let Some(entry) = &resource.entry {
                            if entry.matches(event, options)? {
                                link.remote = resource.url.clone();
                                link.etag = resource.etag.clone();
                                link.accept(event);
                                continue;
                            }
                        }
                    }
                    self.report.skipped += 1;
                    continue;
                }
                if upload && remote.as_ref().is_some_and(|resource| resource.etag == link.etag) {
                    if let Some(event) = write { self.plan.writes.insert(key.clone(), event); }
                } else if remote.as_ref().is_some_and(|resource| resource.etag != link.etag) { self.report.skipped += 1; }
                continue;
            }
            let local = self.doc.tasks.get(&link.task).cloned();
            let version = remote.as_ref().map(|resource| (resource.url.clone(), resource.etag.clone()));
            let proof = || digest(&serde_json::to_vec(&(&account.info.id, policy, key, &link, &version,
                &before["tasks"][&link.task], &before["meta"]["tasks"][&link.task])).unwrap());
            if let Some(task) = &local {
                if removing || task.repeat.is_some() || task.flex.is_some() || task.is_sample() {
                    self.report.skipped += 1;
                    continue;
                }
            }
            let Some(resource) = remote else {
                if link.pending {
                    if let Some(event) = write.filter(|_| upload) { self.plan.writes.insert(key.clone(), event); }
                } else if local.is_none() {
                    forgotten.push(key.clone());
                } else if !policy.deletions {
                    self.report.skipped += 1;
                } else if write.is_none() {
                    self.remove_here.insert(link.task.clone());
                } else {
                    match self.collide(request, proof(), local.as_ref(), None, upload) {
                        Some(Choice::Local) => {
                            forgotten.push(key.clone());
                            self.plan.writes.insert(key.clone(), write.take().unwrap());
                        }
                        Some(Choice::Mailbox) => { self.resolved_here.insert(link.task.clone()); }
                        _ => {}
                    }
                }
                continue;
            };
            if local.is_none() {
                if !upload || !policy.deletions || !removing || before["meta"]["tasks"].get(&link.task).and_then(Value::as_i64).is_none() {
                    self.report.skipped += 1;
                } else if resource.etag == link.etag && !link.pending {
                    self.plan.removals.insert(key.clone());
                } else if let Some(entry) = resource.entry {
                    let mut task = Task { id: link.task.clone(), group_id: (!policy.target.is_empty()).then(|| policy.target.clone()),
                        auto_postpone: Some(false), reminders: Some(Vec::new()), created_at: date::now_ms(), ..Task::default() };
                    let source = link.forwarded_from.clone().unwrap_or_else(|| digest(account.info.id.as_bytes()));
                    task.extra.insert("calendarSource".into(), Value::String(source));
                    entry.update(&mut task, options, None);
                    match self.collide(request, proof(), None, Some(&task), upload) {
                        Some(Choice::Local) => {
                            link.pending = false;
                            link.etag = resource.etag;
                            link.remote = resource.url;
                            self.resolved_there.insert(key.clone());
                        }
                        Some(Choice::Mailbox) => {
                            link.etag = resource.etag;
                            link.remote = resource.url;
                            link.accept(&Event::single(&task, options)?);
                            self.put(task);
                        }
                        _ => {}
                    }
                }
                continue;
            }
            let local = local.unwrap();
            let current = Event::single(&local, options)?;
            if let Some(entry) = resource.entry {
                let mut mailbox = local.clone();
                entry.update(&mut mailbox, options, link.base.as_ref());
                if mailbox.is_milestone() && mailbox.end != mailbox.start { self.report.skipped += 1; continue; }
                let incoming = Event::single(&mailbox, options)?;
                let same = current.signature() == incoming.signature();
                let local_changed = current.signature() != link.hash;
                let remote_changed = incoming.signature() != link.hash;
                if same {
                    link.accept(&current);
                    write = None;
                } else if remote_changed || link.pending {
                    let resolution = if local_changed || link.pending {
                        self.collide(request, proof(), Some(&local), Some(&mailbox), upload)
                    } else { Some(Choice::Mailbox) };
                    match resolution {
                        None => continue,
                        Some(Choice::Local) => {
                            link.pending = false;
                            link.hash = incoming.signature();
                            link.base = Some(incoming);
                            write = Some(current);
                        }
                        Some(choice) => {
                            if choice == Choice::Both {
                                let (_, mut copy) = tasks::duplicate_task(&self.doc, &local, date::now_ms());
                                copy.title = local.title.clone();
                                self.put(copy);
                            }
                            self.put(mailbox);
                            link.accept(&incoming);
                            write = None;
                        }
                    }
                } else {
                    link.accept(&incoming);
                }
            } else if link.base.is_none() && write.is_none() {
                link.base = Some(current);
            }
            link.remote = resource.url;
            link.etag = resource.etag;
            if let Some(event) = write.filter(|_| upload) { self.plan.writes.insert(key.clone(), event); }
        }
        for key in forgotten { account.links.remove(&key); }
        for (uid, mut resource) in inventory.entries {
            if uid.ends_with("@fluentcal") { self.report.skipped += 1; continue; }
            if let Some(entry) = resource.entry.take() { self.import(account, resource, &entry, before)?; }
        }
        if !upload { self.plan.writes.clear(); self.plan.removals.clear(); }
        Ok(())
    }

    fn confirm_deletions(&mut self, account: &mut Account, before: &Value, request: &Request) {
        let here = self.remove_here.len();
        let there = self.plan.removals.len();
        if here + there > 0 {
            let versions: Vec<_> = self.plan.removals.iter().map(|key| &account.links[key]).collect();
            let tasks: Vec<_> = self.remove_here.iter().map(|id| (id, &before["tasks"][id], &before["meta"]["tasks"][id])).collect();
            let token = digest(&serde_json::to_vec(&(&account.info.id, &account.info.policy, versions, tasks)).unwrap());
            if !matches!(request, Request::Sync(Some(value)) if value == &token) {
                self.report.review = Some((there, token));
                self.plan.removals.clear();
                self.remove_here.clear();
            }
        }
        self.plan.review = false;
        self.remove_here.append(&mut self.resolved_here);
        self.plan.removals.append(&mut self.resolved_there);
        self.report.remove_here = if self.report.review.is_some() { here } else { self.remove_here.len() };
        for id in &self.remove_here {
            let edit = tasks::delete_task(&self.doc, id, date::now_ms());
            for (_, task_id, value) in edit.items {
                if let Some(task) = self.doc.tasks.get_mut(&task_id) {
                    if let Some(values) = &mut task.deps { values.retain(|dep| dep != id); }
                }
                self.items.insert(task_id, value.unwrap_or(Value::Null));
            }
            self.doc.tasks.remove(id);
            account.links.remove(&events::key(id, ""));
        }
    }
}

pub(super) fn run(account: &mut Account, store: &Store, before: &Value, plan: Plan, remote: &impl Reader,
                  request: Request, save: impl Fn(&Account) -> Result<()>, begin: impl FnOnce(&mut Account) -> Result<()>) -> Result<Report> {
    let policy = match &request {
        Request::Configure(policy, _) => policy.clone(),
        _ => account.info.policy.clone(),
    };
    let receive = policy.direction != Direction::Upload;
    if receive && (!matches!(policy.minutes, 5 | 15 | 30) || account.info.options.group.as_ref().is_some_and(|group| group != &policy.target)
        || (!policy.target.is_empty() && before["groups"].get(&policy.target).is_none())) { return Err(SyncError::config(tr("请检查下载分组和同步范围"))); }
    if matches!(request, Request::Configure(..)) { account.google_sync_token = None; }
    account.info.policy = policy;
    let recover = !receive && account.info.provider == Provider::Qq && account.links.values().any(|link| link.pending);
    let mut inventory = if receive || recover { remote.scan(account)? } else { Inventory::default() };
    let next_token = inventory.google_sync_token.take();
    if inventory.google_full_scan { account.google_sync_token = None; }
    let ignored = inventory.skipped;
    let preview = matches!(request, Request::Configure(..)).then(|| inventory.proof(account, &account.info.policy, before, &plan));
    account.info.configure_first = false;
    let mut changes = Changes { doc: Doc::from_value(before), items: Map::new(), remove_here: BTreeSet::new(),
        resolved_here: BTreeSet::new(), resolved_there: BTreeSet::new(), plan, report: Report::default() };
    let prior_links = account.info.channel.as_ref().map(|_| account.links.clone());
    if receive { changes.compare(account, inventory, before, &request)?; }
    else if recover { recover_uploads(account, &mut changes.plan, &mut changes.report, inventory)?; }
    let here = changes.remove_here.len();
    let there = changes.plan.removals.len();
    if let Request::Configure(_, confirmation) = &request {
        if confirmation != &preview {
            let mut report = changes.report;
            report.preview = preview;
            report.written = changes.plan.writes.len();
            report.deleted = there;
            report.remove_here = here;
            report.skipped += changes.plan.skipped;
            return Ok(report);
        }
    }
    if receive { changes.confirm_deletions(account, before, &request); }
    else if there > 0 { changes.plan.review = true; }
    // An incremental scan reconstructs unchanged entries from the accepted links.
    // Replay unresolved edits and deletions until a later round accepts them.
    if changes.report.review.is_none() && changes.report.conflicts == 0 && changes.report.skipped == ignored {
        account.google_sync_token = next_token;
    }
    if let Some(prior) = prior_links {
        if changes.items.is_empty() && changes.plan.writes.is_empty() && changes.plan.removals.is_empty()
            && account.links == prior {
            if account.info.provider == Provider::Google { save(account)?; }
            changes.report.linked = account.linked_count();
            changes.report.skipped += changes.plan.skipped;
            changes.report.undated = changes.plan.undated;
            return Ok(changes.report);
        }
        begin(account)?;
    }
    if !changes.items.is_empty() || matches!(request, Request::Configure(..)) {
        let local = changes.report.downloaded + changes.remove_here.len();
        if local > 0 { remote.progress(super::SyncProgress::Saving(local)); }
        store.backup("pre-calendar").map_err(|_| save_failed())?;
    }
    let mut expected = store.data_gen();
    if !changes.items.is_empty() {
        expected = expected.wrapping_add(1);
        if !matches!(request, Request::Resolve(_, Choice::Both)) { changes.report.applied_generation = Some(expected); }
    }
    if !store.apply_calendar(before, changes.items) { return Err(changed()); }
    if !store.flush() { return Err(save_failed()); }
    save(account)?;
    apply(account, changes.plan, changes.report, None, remote, save, || store.data_gen() == expected)
}
