use super::*;
use zeron_proto::{
    SidebarSection, SidebarSectionChange, pin_order_key_between, section_insert_index,
    valid_pin_order_key,
};

const SECTIONS: &str = "sidebarSections";
const LOCATIONS: &str = "sidebarLocations";
const OPENED_PREFIX: &str = "opened:";

impl RegistryDoc {
    pub(super) fn observe_sidebar_row(&mut self, kind: &str, id: &str) {
        if let Some(clock) = self
            .overlay_row(kind, id)
            .and_then(|r| r.max_clock().map(str::to_owned))
        {
            let mut parts = clock.splitn(3, '-');
            if let (Some(ms), Some(counter)) = (
                parts.next().and_then(|v| v.parse::<i64>().ok()),
                parts.next().and_then(|v| v.parse::<u32>().ok()),
            ) {
                if (ms, counter) > (self.clock.last_ms, self.clock.counter) {
                    self.clock.last_ms = ms;
                    self.clock.counter = counter;
                }
            }
        }
    }

    fn sidebar_location(&self, id: &str, pin: Option<&RegistryRow>) -> String {
        Self::location_in(self.overlay_row(LOCATIONS, id).as_ref(), pin)
    }

    fn location_in(location: Option<&RegistryRow>, pin: Option<&RegistryRow>) -> String {
        let location_clock = location.and_then(|r| r.clocks.get("location"));
        let pin_clock = pin.and_then(|r| r.clocks.get("pinned"));
        if location_clock.is_some() && location_clock >= pin_clock {
            return location
                .and_then(|r| {
                    r.fields
                        .get("location")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
        }
        if pin
            .and_then(|r| r.fields.get("pinned"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            "pinned".into()
        } else {
            String::new()
        }
    }

    pub(super) fn sidebar_section_of(&self, id: &str) -> Option<String> {
        let at = self.sidebar_location(id, self.overlay_row(KIND_SIDEBAR_PINS, id).as_ref());
        (!at.is_empty() && at != "pinned" && self.live_sidebar_section(&at)).then_some(at)
    }

    pub(super) fn pin_sidebar_section(&mut self, id: &str, pinned: bool) {
        if self.live_sidebar_section(id) {
            self.observe_sidebar_row(SECTIONS, id);
            self.write(
                SECTIONS,
                id,
                OpKind::Upsert,
                fields([("pinned", json!(pinned))]),
            );
        }
    }

    /// Puts `opened` in the group of the chats `opener` opened: a group the
    /// person made that `opener` sits in, else `opener`'s own (`opened:<id>`,
    /// with `opener` in it when it had no group). A chat standing in
    /// another chat's own group (a lead its chat opened) gets its own group
    /// beside it, folded, rather than filling that one.
    pub fn group_opened(&mut self, opener: &str, opened: &str, name: &str) -> Result<(), DocError> {
        use SidebarSectionChange::*;
        let own = format!("{OPENED_PREFIX}{opener}");
        let section = match self.sidebar_section_of(opener) {
            Some(id) if id == own || !id.starts_with(OPENED_PREFIX) => id,
            at => {
                if self.may_create_section(&own) {
                    let name: String = name.trim().chars().take(120).collect();
                    self.change_sidebar_section(&Create {
                        id: own.clone(),
                        name: if name.is_empty() { "Chat".into() } else { name },
                    })?;
                    // (Only a lead's group starts folded: the phones hide a folded group's every row, the chat that heads it too.)
                    if at.is_none() {
                        self.change_sidebar_section(&Assign {
                            session_id: opener.into(),
                            section_id: Some(own.clone()),
                            after: None,
                            before: None,
                        })?;
                    } else {
                        self.change_sidebar_section(&Collapse {
                            id: own.clone(),
                            collapsed: true,
                        })?;
                    }
                } else if !self.live_sidebar_section(&own) {
                    // (The person deleted it: what it opens stays out.)
                    return Ok(());
                }
                own
            }
        };
        if self.overlay_row(KIND_CHATS, opened).is_none() {
            return Err(DocError::Schema("Session no longer exists".into()));
        }
        // (Not Assign, which unfolds the group: a folded one stays folded.)
        self.write_sidebar_placement(opened, &section, &None, &None)
    }

    pub(super) fn sidebar_location_is_pinned(&self, id: &str, pin: &RegistryRow) -> bool {
        self.sidebar_location(id, Some(pin)) == "pinned"
    }

    pub(super) fn write_sidebar_location(&mut self, id: &str, location: &str) {
        self.observe_sidebar_row(LOCATIONS, id);
        self.observe_sidebar_row(KIND_SIDEBAR_PINS, id);
        self.write(
            LOCATIONS,
            id,
            OpKind::Upsert,
            fields([("location", json!(location))]),
        );
    }

    fn ordered_sidebar_sections(&self) -> Vec<(RegistryRow, Option<String>)> {
        let mut rows: Vec<_> = self
            .overlay_rows(SECTIONS)
            .into_iter()
            .filter(|row| row.fields.get("deleted").and_then(Value::as_bool) != Some(true))
            .map(|row| {
                let key = row
                    .fields
                    .get("orderKey")
                    .and_then(Value::as_str)
                    .filter(|key| valid_pin_order_key(key))
                    .map(str::to_owned);
                (row, key)
            })
            .collect();
        fn created(row: &RegistryRow) -> Option<&str> {
            row.fields.get("createdAt").and_then(Value::as_str)
        }
        rows.sort_by(|(a, x), (b, y)| match (x, y) {
            (Some(x), Some(y)) => x.cmp(y).then(a.id.cmp(&b.id)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => created(a).cmp(&created(b)).then(a.id.cmp(&b.id)),
        });
        rows
    }

    pub(super) fn sidebar_sections(&self) -> Vec<SidebarSection> {
        let mut members = self.sidebar_members();
        self.ordered_sidebar_sections()
            .into_iter()
            .filter_map(|(row, _)| {
                let session_ids = members
                    .remove(&row.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                Some(SidebarSection {
                    name: row.fields.get("name")?.as_str()?.into(),
                    collapsed: row
                        .fields
                        .get("collapsed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    pinned: row
                        .fields
                        .get("pinned")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    id: row.id,
                    session_ids,
                })
            })
            .collect()
    }

    /// The sessions of every place, in the place's order.
    fn sidebar_members(&self) -> HashMap<String, Vec<(String, Option<String>)>> {
        let pins: HashMap<String, RegistryRow> = self
            .overlay_rows(KIND_SIDEBAR_PINS)
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
        let mut members: HashMap<_, Vec<(String, Option<String>)>> = HashMap::new();
        for r in self.overlay_rows(LOCATIONS) {
            let key = r
                .fields
                .get("orderKey")
                .and_then(Value::as_str)
                .filter(|key| valid_pin_order_key(key))
                .filter(|_| r.clocks.get("orderKey") >= r.clocks.get("location"))
                .map(str::to_owned);
            let place = Self::location_in(Some(&r), pins.get(&r.id));
            members.entry(place).or_default().push((r.id, key));
        }
        for members in members.values_mut() {
            members.sort_by(|a, b| match (&a.1, &b.1) {
                (Some(x), Some(y)) => x.cmp(y).then(a.0.cmp(&b.0)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.0.cmp(&b.0),
            });
        }
        members
    }

    fn place_in_sidebar_section(
        &mut self,
        section: &str,
        session: &str,
        after: &Option<String>,
        before: &Option<String>,
    ) -> Result<(String, String), DocError> {
        let members = self.sidebar_members().remove(section).unwrap_or_default();
        self.place_among(LOCATIONS, members, session, after, before)
    }

    fn place_among(
        &mut self,
        kind: &str,
        mut members: Vec<(String, Option<String>)>,
        moving: &str,
        after: &Option<String>,
        before: &Option<String>,
    ) -> Result<(String, String), DocError> {
        members.retain(|(id, _)| id != moving);
        if members.iter().any(|(_, key)| key.is_none()) {
            let last = members.iter().rev().find_map(|(_, key)| key.clone());
            let fits = pin_order_key_between(last.as_deref(), None, "probe").is_ok();
            let mut lower = if fits { last } else { None };
            for (id, key) in &mut members {
                if fits && key.is_some() {
                    continue;
                }
                self.observe_sidebar_row(kind, id);
                let hlc = self.next_hlc();
                let next = pin_order_key_between(lower.as_deref(), None, &hlc)
                    .map_err(|e| DocError::Schema(e.into()))?;
                self.enqueue_ops(vec![RowOp {
                    kind: kind.into(),
                    id: id.clone(),
                    op: OpKind::Upsert,
                    set: Some(fields([("orderKey", json!(next))])),
                    hlc,
                    clocks: None,
                }]);
                *key = Some(next.clone());
                lower = Some(next);
            }
        }
        let ids: Vec<String> = members.iter().map(|(id, _)| id.clone()).collect();
        let index = section_insert_index(&ids, after, before);
        let lower = index
            .checked_sub(1)
            .and_then(|i| members.get(i))
            .and_then(|(_, key)| key.as_deref());
        let upper = members.get(index).and_then(|(_, key)| key.as_deref());
        let hlc = self.next_hlc();
        let key =
            pin_order_key_between(lower, upper, &hlc).map_err(|e| DocError::Schema(e.into()))?;
        Ok((key, hlc))
    }

    fn write_sidebar_placement(
        &mut self,
        session: &str,
        section: &str,
        after: &Option<String>,
        before: &Option<String>,
    ) -> Result<(), DocError> {
        self.observe_sidebar_row(LOCATIONS, session);
        self.observe_sidebar_row(KIND_SIDEBAR_PINS, session);
        let (key, hlc) = self.place_in_sidebar_section(section, session, after, before)?;
        self.enqueue_ops(vec![RowOp {
            kind: LOCATIONS.into(),
            id: session.into(),
            op: OpKind::Upsert,
            set: Some(fields([
                ("location", json!(section)),
                ("orderKey", json!(key)),
            ])),
            hlc,
            clocks: None,
        }]);
        Ok(())
    }

    fn live_sidebar_section(&self, id: &str) -> bool {
        self.overlay_row(SECTIONS, id)
            .is_some_and(|r| r.fields.get("deleted").and_then(Value::as_bool) != Some(true))
    }

    fn cleared_sidebar_section(&self, id: &str) -> bool {
        !self.live_sidebar_section(id)
            && self
                .overlay_row(SECTIONS, id)
                .is_some_and(|r| r.fields.get("cleared").and_then(Value::as_bool) == Some(true))
    }

    /// A group cleared out may be made again; one the person deleted stays gone.
    fn may_create_section(&self, id: &str) -> bool {
        self.overlay_row(SECTIONS, id).is_none() || self.cleared_sidebar_section(id)
    }

    /// Takes a group away with the chats cleared out of it, or brings it back with them.
    pub(super) fn clear_sidebar_section(&mut self, id: &str, gone: bool) {
        let applies = if gone {
            self.live_sidebar_section(id)
        } else {
            self.cleared_sidebar_section(id)
        };
        if applies {
            self.observe_sidebar_row(SECTIONS, id);
            self.write(
                SECTIONS,
                id,
                OpKind::Upsert,
                fields([("deleted", json!(gone)), ("cleared", json!(gone))]),
            );
        }
    }

    pub(super) fn change_sidebar_section(
        &mut self,
        change: &SidebarSectionChange,
    ) -> Result<(), DocError> {
        use SidebarSectionChange::*;
        let valid_section_id = |id: &str| valid_row_id(id) && id != "pinned";
        let valid_name = |name: &str| !name.trim().is_empty() && name.chars().count() <= 120;
        match change {
            Create { id, name } | Rename { id, name }
                if !valid_section_id(id) || !valid_name(name) =>
            {
                return Err(DocError::Schema("Invalid section name or ID".into()));
            }
            Collapse { id, .. } | Pin { id, .. } | Delete { id } if !valid_section_id(id) => {
                return Err(DocError::Schema("Invalid section ID".into()));
            }
            Assign {
                session_id,
                section_id,
                after,
                before,
            } if !valid_row_id(session_id)
                || section_id.as_ref().is_some_and(|id| !valid_section_id(id))
                || [after, before]
                    .into_iter()
                    .flatten()
                    .any(|anchor| !valid_row_id(anchor)) =>
            {
                return Err(DocError::Schema("Invalid section membership".into()));
            }
            Move { id, after, before }
                if !valid_section_id(id)
                    || [after, before]
                        .into_iter()
                        .flatten()
                        .any(|anchor| !valid_section_id(anchor)) =>
            {
                return Err(DocError::Schema("Invalid section move".into()));
            }
            Import { sections }
                if sections.iter().any(|s| {
                    !valid_section_id(&s.id)
                        || !valid_name(&s.name)
                        || s.session_ids.iter().any(|id| !valid_row_id(id))
                }) =>
            {
                return Err(DocError::Schema("Invalid section import".into()));
            }
            _ => {}
        }
        self.initialize_sidebar_pins();
        match change {
            Create { id, name } => {
                if self.may_create_section(id) {
                    self.observe_sidebar_row(SECTIONS, id);
                    let created = self.next_hlc();
                    self.write(
                        SECTIONS,
                        id,
                        OpKind::Upsert,
                        fields([
                            ("name", json!(name)),
                            ("collapsed", json!(false)),
                            ("deleted", json!(false)),
                            ("cleared", json!(false)),
                            ("createdAt", json!(created)),
                        ]),
                    );
                }
            }
            Rename { id, name } => {
                if self.live_sidebar_section(id) {
                    self.observe_sidebar_row(SECTIONS, id);
                    self.write(
                        SECTIONS,
                        id,
                        OpKind::Upsert,
                        fields([("name", json!(name))]),
                    );
                }
            }
            Collapse { id, collapsed } => {
                if self.live_sidebar_section(id) {
                    self.observe_sidebar_row(SECTIONS, id);
                    self.write(
                        SECTIONS,
                        id,
                        OpKind::Upsert,
                        fields([("collapsed", json!(collapsed))]),
                    );
                }
            }
            Pin { id, pinned } => self.pin_sidebar_section(id, *pinned),
            Delete { id } => {
                self.observe_sidebar_row(SECTIONS, id);
                self.write(
                    SECTIONS,
                    id,
                    OpKind::Upsert,
                    fields([("deleted", json!(true)), ("cleared", json!(false))]),
                );
            }
            Assign {
                session_id,
                section_id,
                after,
                before,
            } => {
                if section_id
                    .as_ref()
                    .is_some_and(|id| !self.live_sidebar_section(id))
                {
                    return Err(DocError::Schema("Section no longer exists".into()));
                }
                if self.overlay_row(KIND_CHATS, session_id).is_none() {
                    return Err(DocError::Schema("Session no longer exists".into()));
                }
                let was_pinned = self.sidebar_location(
                    session_id,
                    self.overlay_row(KIND_SIDEBAR_PINS, session_id).as_ref(),
                ) == "pinned";
                self.observe_sidebar_row(KIND_SIDEBAR_PINS, session_id);
                self.write(
                    KIND_SIDEBAR_PINS,
                    session_id,
                    OpKind::Upsert,
                    fields([("pinned", json!(false))]),
                );
                match section_id {
                    Some(id) => self.write_sidebar_placement(session_id, id, after, before)?,
                    None => self.write_sidebar_location(session_id, ""),
                }
                if let Some(id) = section_id {
                    self.change_sidebar_section(&Collapse {
                        id: id.clone(),
                        collapsed: false,
                    })?;
                    if was_pinned {
                        self.pin_sidebar_section(id, true);
                    }
                }
            }
            Import { sections } => {
                for section in sections {
                    if self.overlay_row(SECTIONS, &section.id).is_some() {
                        continue;
                    }
                    self.change_sidebar_section(&Create {
                        id: section.id.clone(),
                        name: section.name.clone(),
                    })?;
                    for id in &section.session_ids {
                        if self.overlay_row(LOCATIONS, id).is_none()
                            && !self.ordered_sidebar_pins().iter().any(|(pin, _)| pin == id)
                            && self.overlay_row(KIND_CHATS, id).is_some()
                        {
                            self.write_sidebar_placement(id, &section.id, &None, &None)?;
                        }
                    }
                    self.change_sidebar_section(&Collapse {
                        id: section.id.clone(),
                        collapsed: section.collapsed,
                    })?;
                }
            }
            Move { id, after, before } => {
                if self.live_sidebar_section(id) {
                    self.observe_sidebar_row(SECTIONS, id);
                    let sections = self
                        .ordered_sidebar_sections()
                        .into_iter()
                        .map(|(row, key)| (row.id, key))
                        .collect();
                    let (key, hlc) = self.place_among(SECTIONS, sections, id, after, before)?;
                    self.enqueue_ops(vec![RowOp {
                        kind: SECTIONS.into(),
                        id: id.clone(),
                        op: OpKind::Upsert,
                        set: Some(fields([("orderKey", json!(key))])),
                        hlc,
                        clocks: None,
                    }]);
                }
            }
        }
        Ok(())
    }
}
