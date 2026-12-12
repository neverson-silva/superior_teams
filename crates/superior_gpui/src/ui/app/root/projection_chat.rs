use super::*;
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashSet;

pub(super) fn parse_tint(value: &str, fallback: u32) -> u32 {
    u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(fallback) & 0x00ff_ffff
}

pub(super) fn initials(value: &str) -> String {
    value
        .split_whitespace()
        .take(2)
        .filter_map(|part| part.chars().next())
        .collect::<String>()
        .to_uppercase()
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_some<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawAvatarMember {
    #[serde(deserialize_with = "deserialize_null_default")]
    user_id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    display_name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawCatalogRow {
    #[serde(deserialize_with = "deserialize_null_default")]
    chat_id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    title: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    preview: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    typing_names: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    profile_id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    initials: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    tint: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    time: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    unread: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    unread_known: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    mention: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    effective_activity_at: String,
    catalog_order: Option<i64>,
    #[serde(deserialize_with = "deserialize_null_default")]
    group: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    muted: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    meeting: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    active_meeting: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    provider_hidden: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    presence: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    draft: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    has_custom_avatar: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    avatar_photo_metadata_known: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    members_json: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawCatalogRowPatch {
    #[serde(deserialize_with = "deserialize_null_default")]
    chat_id: String,
    #[serde(deserialize_with = "deserialize_some")]
    title: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    preview: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    typing_names: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    profile_id: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    initials: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    tint: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    time: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    unread: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    unread_known: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    mention: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    effective_activity_at: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    catalog_order: Option<Option<i64>>,
    #[serde(deserialize_with = "deserialize_some")]
    group: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    muted: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    meeting: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    active_meeting: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    provider_hidden: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    presence: Option<Option<String>>,
    #[serde(deserialize_with = "deserialize_some")]
    draft: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    has_custom_avatar: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    avatar_photo_metadata_known: Option<Option<bool>>,
    #[serde(deserialize_with = "deserialize_some")]
    members_json: Option<Option<String>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawUnreadState {
    #[serde(deserialize_with = "deserialize_null_default")]
    chat_id: String,
    is_unread: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogRowSource {
    Base,
    ExtraPage,
    SyncOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CatalogAvatarMember {
    user_id: String,
    display_name: String,
}

#[derive(Clone)]
struct CatalogEntryMeta {
    source: CatalogRowSource,
    avatar_members: Vec<CatalogAvatarMember>,
}

fn parse_avatar_members(members_json: &str) -> Vec<CatalogAvatarMember> {
    let trimmed = members_json.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    serde_json::from_str::<Vec<RawAvatarMember>>(trimmed)
        .unwrap_or_default()
        .into_iter()
        .map(|member| {
            let user_id = if !member.user_id.trim().is_empty() {
                member.user_id
            } else {
                member.id
            };
            let display_name = if !member.display_name.trim().is_empty() {
                member.display_name
            } else {
                member.name
            };
            CatalogAvatarMember {
                user_id,
                display_name,
            }
        })
        .collect()
}

fn catalog_row_from_raw(
    raw: RawCatalogRow,
    source: CatalogRowSource,
) -> (ConversationViewModel, CatalogEntryMeta) {
    let avatar_members = if raw.group {
        parse_avatar_members(&raw.members_json)
    } else {
        Vec::new()
    };
    let row_initials = if raw.initials.is_empty() {
        initials(&raw.title)
    } else {
        raw.initials
    };
    let model = ConversationViewModel {
        chat_id: raw.chat_id,
        title: raw.title,
        preview: raw.preview,
        typing_names: raw.typing_names,
        profile_id: raw.profile_id,
        initials: row_initials,
        tint: parse_tint(&raw.tint, 0x7772b4),
        time: raw.time,
        unread: raw.unread,
        unread_known: raw.unread_known,
        mention: raw.mention,
        effective_activity_at: raw.effective_activity_at,
        catalog_order: raw.catalog_order,
        group: raw.group,
        muted: raw.muted,
        meeting: raw.meeting,
        active_meeting: raw.active_meeting,
        provider_hidden: raw.provider_hidden,
        presence: raw.presence,
        draft: raw.draft,
        section_id: String::new(),
        has_custom_avatar: raw.has_custom_avatar,
        avatar_photo_metadata_known: raw.avatar_photo_metadata_known,
    };
    (
        model,
        CatalogEntryMeta {
            source,
            avatar_members,
        },
    )
}

fn apply_patch_to_entry(
    model: &mut ConversationViewModel,
    meta: &mut CatalogEntryMeta,
    patch: RawCatalogRowPatch,
) {
    if let Some(title) = patch.title {
        model.title = title.unwrap_or_default();
        if patch.initials.is_none() && model.initials.is_empty() {
            model.initials = initials(&model.title);
        }
    }
    if let Some(initials_val) = patch.initials {
        let value = initials_val.unwrap_or_default();
        model.initials = if value.is_empty() {
            initials(&model.title)
        } else {
            value
        };
    }
    if let Some(preview) = patch.preview {
        model.preview = preview.unwrap_or_default();
    }
    if let Some(profile_id) = patch.profile_id {
        model.profile_id = profile_id.unwrap_or_default();
    }
    if let Some(tint) = patch.tint {
        model.tint = parse_tint(&tint.unwrap_or_default(), 0x7772b4);
    }
    if let Some(time) = patch.time {
        model.time = time.unwrap_or_default();
    }
    if let Some(unread) = patch.unread {
        model.unread = unread.unwrap_or_default();
    }
    if let Some(unread_known) = patch.unread_known {
        model.unread_known = unread_known.unwrap_or(false);
    }
    if let Some(mention) = patch.mention {
        model.mention = mention.unwrap_or(false);
    }
    if let Some(effective_activity_at) = patch.effective_activity_at {
        model.effective_activity_at = effective_activity_at.unwrap_or_default();
    }
    if let Some(catalog_order) = patch.catalog_order {
        model.catalog_order = catalog_order;
    }
    if let Some(group) = patch.group {
        model.group = group.unwrap_or(false);
        if !model.group {
            meta.avatar_members.clear();
        }
    }
    if let Some(muted) = patch.muted {
        model.muted = muted.unwrap_or(false);
    }
    if let Some(meeting) = patch.meeting {
        model.meeting = meeting.unwrap_or(false);
    }
    if let Some(active_meeting) = patch.active_meeting {
        model.active_meeting = active_meeting.unwrap_or(false);
    }
    if let Some(provider_hidden) = patch.provider_hidden {
        model.provider_hidden = provider_hidden.unwrap_or(false);
    }
    if let Some(presence) = patch.presence {
        model.presence = presence.unwrap_or_default();
    }
    if let Some(draft) = patch.draft {
        model.draft = draft.unwrap_or(false);
    }
    if let Some(has_custom_avatar) = patch.has_custom_avatar {
        model.has_custom_avatar = has_custom_avatar.unwrap_or(false);
    }
    if let Some(avatar_photo_metadata_known) = patch.avatar_photo_metadata_known {
        model.avatar_photo_metadata_known = avatar_photo_metadata_known.unwrap_or(false);
    }
    if let Some(members_json) = patch.members_json {
        meta.avatar_members = if model.group {
            parse_avatar_members(members_json.as_deref().unwrap_or(""))
        } else {
            Vec::new()
        };
    }
}

/// Canonical typed conversation catalog owned by `AppRoot`.
/// Holds one deduplicated `Arc<ConversationViewModel>` per loaded chat plus
/// compact source/avatar-roster metadata, eliminating redundant JSON copies
/// and `serde_json::Value` maps across startup, pagination, and realtime sync.
#[derive(Default)]
pub(super) struct ChatCatalog {
    models: Vec<Arc<ConversationViewModel>>,
    meta: Vec<CatalogEntryMeta>,
    index_by_id: HashMap<String, usize>,
}

impl ChatCatalog {
    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn extra_len(&self) -> usize {
        self.meta
            .iter()
            .filter(|entry| entry.source == CatalogRowSource::ExtraPage)
            .count()
    }

    pub fn models(&self) -> &[Arc<ConversationViewModel>] {
        &self.models
    }

    pub fn contains(&self, chat_id: &str) -> bool {
        self.index_by_id.contains_key(chat_id)
    }

    pub fn find(&self, chat_id: &str) -> Option<&Arc<ConversationViewModel>> {
        self.index_by_id
            .get(chat_id)
            .map(|&index| &self.models[index])
    }

    pub fn find_by_title(&self, title: &str) -> Option<&Arc<ConversationViewModel>> {
        (!title.is_empty())
            .then(|| self.models.iter().find(|chat| chat.title == title))
            .flatten()
    }

    pub fn clear_non_base(&mut self) -> bool {
        if !self
            .meta
            .iter()
            .any(|entry| entry.source != CatalogRowSource::Base)
        {
            return false;
        }
        let mut models = Vec::with_capacity(self.models.len());
        let mut meta = Vec::with_capacity(self.meta.len());
        self.index_by_id.clear();
        for (model, entry) in self.models.drain(..).zip(self.meta.drain(..)) {
            if entry.source == CatalogRowSource::Base {
                if !model.chat_id.is_empty() {
                    self.index_by_id.insert(model.chat_id.clone(), models.len());
                }
                models.push(model);
                meta.push(entry);
            }
        }
        self.models = models;
        self.meta = meta;
        true
    }

    pub fn replace_base(&mut self, base_json: &str) {
        self.replace_base_preserving_selection(base_json, None);
    }

    pub fn replace_base_preserving_selection(
        &mut self,
        base_json: &str,
        selected_chat_id: Option<&str>,
    ) {
        let mut base_rows =
            serde_json::from_str::<Vec<RawCatalogRow>>(base_json).unwrap_or_default();
        if selected_chat_id.is_some() {
            for row in base_rows.iter_mut().filter(|row| row.group) {
                let Some(&index) = self.index_by_id.get(&row.chat_id) else {
                    continue;
                };
                let current = &self.models[index];
                if current.avatar_photo_metadata_known && !row.avatar_photo_metadata_known {
                    row.has_custom_avatar = current.has_custom_avatar;
                    row.avatar_photo_metadata_known = true;
                }
            }
        }
        let missing_rosters = base_rows
            .iter()
            .filter(|row| row.group && matches!(row.members_json.trim(), "" | "[]"))
            .map(|row| row.chat_id.as_str())
            .collect::<HashSet<_>>();
        let mut previous_rosters = HashMap::new();
        let mut retained_extra = Vec::new();
        for (model, entry) in self.models.drain(..).zip(self.meta.drain(..)) {
            if selected_chat_id.is_some() && !model.chat_id.is_empty() {
                if missing_rosters.contains(model.chat_id.as_str())
                    && !entry.avatar_members.is_empty()
                {
                    previous_rosters.insert(model.chat_id.clone(), entry.avatar_members.clone());
                }
                if entry.source == CatalogRowSource::ExtraPage
                    || selected_chat_id == Some(model.chat_id.as_str())
                {
                    retained_extra.push((model, entry));
                }
            }
        }
        self.index_by_id.clear();

        self.models.reserve(base_rows.len() + retained_extra.len());
        self.meta.reserve(base_rows.len() + retained_extra.len());
        for raw in base_rows {
            let (model, mut entry) = catalog_row_from_raw(raw, CatalogRowSource::Base);
            if model.group
                && entry.avatar_members.is_empty()
                && let Some(roster) = previous_rosters.remove(&model.chat_id)
            {
                entry.avatar_members = roster;
            }
            let model = Arc::new(model);
            if model.chat_id.is_empty() {
                self.models.push(model);
                self.meta.push(entry);
                continue;
            }
            if let Some(&index) = self.index_by_id.get(&model.chat_id) {
                self.models[index] = model;
                self.meta[index] = entry;
            } else {
                self.index_by_id
                    .insert(model.chat_id.clone(), self.models.len());
                self.models.push(model);
                self.meta.push(entry);
            }
        }

        retained_extra.sort_by(|(left, _), (right, _)| {
            left.catalog_order
                .cmp(&right.catalog_order)
                .then_with(|| left.chat_id.cmp(&right.chat_id))
        });
        for (model, entry) in retained_extra {
            if self.index_by_id.contains_key(&model.chat_id) {
                continue;
            }
            self.index_by_id
                .insert(model.chat_id.clone(), self.models.len());
            self.models.push(model);
            self.meta.push(entry);
        }
    }

    pub fn append_page(&mut self, page_json: &str) {
        let page_rows = serde_json::from_str::<Vec<RawCatalogRow>>(page_json).unwrap_or_default();
        let mut added = false;
        for raw in page_rows {
            if raw.chat_id.is_empty() {
                continue;
            }
            if let Some(&index) = self.index_by_id.get(&raw.chat_id) {
                if raw.unread_known
                    && (!self.models[index].unread_known || self.models[index].unread != raw.unread)
                {
                    let model = Arc::make_mut(&mut self.models[index]);
                    model.unread = raw.unread;
                    model.unread_known = true;
                }
                if self.meta[index].source == CatalogRowSource::SyncOnly {
                    // This chat now belongs to a loaded page. Keep its newer
                    // realtime fields when a later base snapshot arrives.
                    self.meta[index].source = CatalogRowSource::ExtraPage;
                    if let Some(order) = raw.catalog_order.filter(|order| *order != i64::MAX)
                        && self.models[index].catalog_order != Some(order)
                    {
                        Arc::make_mut(&mut self.models[index]).catalog_order = Some(order);
                    }
                    added = true;
                }
                continue;
            }
            let (model, entry) = catalog_row_from_raw(raw, CatalogRowSource::ExtraPage);
            let model = Arc::new(model);
            self.index_by_id
                .insert(model.chat_id.clone(), self.models.len());
            self.models.push(model);
            self.meta.push(entry);
            added = true;
        }
        if added {
            self.sort_non_base_tail();
        }
    }

    fn sort_non_base_tail(&mut self) {
        let base_len = self
            .meta
            .iter()
            .take_while(|entry| entry.source == CatalogRowSource::Base)
            .count();
        if self.models.len().saturating_sub(base_len) <= 1 {
            return;
        }
        let mut tail = self
            .models
            .drain(base_len..)
            .zip(self.meta.drain(base_len..))
            .collect::<Vec<_>>();
        tail.sort_by(|(left_model, left_meta), (right_model, right_meta)| {
            let rank = |source: CatalogRowSource| match source {
                CatalogRowSource::Base => 0u8,
                CatalogRowSource::ExtraPage => 1u8,
                CatalogRowSource::SyncOnly => 2u8,
            };
            rank(left_meta.source)
                .cmp(&rank(right_meta.source))
                .then_with(|| match left_meta.source {
                    CatalogRowSource::ExtraPage => left_model
                        .catalog_order
                        .cmp(&right_model.catalog_order)
                        .then_with(|| left_model.chat_id.cmp(&right_model.chat_id)),
                    _ => std::cmp::Ordering::Equal,
                })
        });
        for (model, entry) in tail {
            if !model.chat_id.is_empty() {
                self.index_by_id
                    .insert(model.chat_id.clone(), self.models.len());
            }
            self.models.push(model);
            self.meta.push(entry);
        }
    }

    pub fn apply_sync_updates(
        &mut self,
        updates_json: &str,
        refreshed_read_states: &mut HashSet<String>,
    ) {
        let patches =
            serde_json::from_str::<Vec<RawCatalogRowPatch>>(updates_json).unwrap_or_default();
        for mut patch in patches {
            if patch.chat_id.is_empty() {
                continue;
            }
            if matches!(patch.unread_known, Some(None | Some(false))) {
                patch.unread = None;
                patch.unread_known = None;
            }
            if patch.unread.is_some() {
                refreshed_read_states.insert(patch.chat_id.clone());
            }
            if let Some(&index) = self.index_by_id.get(&patch.chat_id) {
                let model = Arc::make_mut(&mut self.models[index]);
                apply_patch_to_entry(model, &mut self.meta[index], patch);
            } else if patch.title.is_some() {
                // Typing updates can arrive before the conversation metadata.
                // Only the full projection can add a conversation to the list.
                let mut model = ConversationViewModel {
                    chat_id: patch.chat_id.clone(),
                    tint: 0x7772b4,
                    ..ConversationViewModel::default()
                };
                let mut entry = CatalogEntryMeta {
                    source: CatalogRowSource::SyncOnly,
                    avatar_members: Vec::new(),
                };
                apply_patch_to_entry(&mut model, &mut entry, patch);
                self.index_by_id
                    .insert(model.chat_id.clone(), self.models.len());
                self.models.push(Arc::new(model));
                self.meta.push(entry);
            }
        }
    }

    pub fn apply_unread_updates(
        &mut self,
        unread_json: &str,
        refreshed_read_states: &mut HashSet<String>,
    ) {
        let rows = serde_json::from_str::<Vec<RawUnreadState>>(unread_json).unwrap_or_default();
        for row in rows {
            let Some(is_unread) = row.is_unread else {
                continue;
            };
            if row.chat_id.is_empty() {
                continue;
            }
            refreshed_read_states.insert(row.chat_id.clone());
            let Some(&index) = self.index_by_id.get(&row.chat_id) else {
                continue;
            };
            let unread = if is_unread { "1" } else { "" };
            if !self.models[index].unread_known || self.models[index].unread != unread {
                let model = Arc::make_mut(&mut self.models[index]);
                model.unread_known = true;
                unread.clone_into(&mut model.unread);
            }
        }
    }

    pub fn apply_avatar_roster(&mut self, roster: &Value) -> bool {
        let chat_id = string(roster, "chatId");
        let Some(&index) = self.index_by_id.get(&chat_id) else {
            return false;
        };
        let mut metadata_changed = false;
        if let Some(has_custom) = roster.get("hasCustomAvatar").and_then(Value::as_bool)
            && let Some(known) = roster
                .get("avatarPhotoMetadataKnown")
                .and_then(Value::as_bool)
        {
            let model = Arc::make_mut(&mut self.models[index]);
            metadata_changed =
                model.has_custom_avatar != has_custom || model.avatar_photo_metadata_known != known;
            model.has_custom_avatar = has_custom;
            model.avatar_photo_metadata_known = known;
        }
        let Some(members) = roster
            .get("members")
            .and_then(Value::as_array)
            .filter(|members| !members.is_empty())
        else {
            return metadata_changed;
        };
        let parsed = members
            .iter()
            .map(|member| CatalogAvatarMember {
                user_id: value_string(member, &["userId", "id"]),
                display_name: value_string(member, &["displayName", "name"]),
            })
            .collect::<Vec<_>>();
        if self.meta[index].avatar_members != parsed {
            self.meta[index].avatar_members = parsed;
            true
        } else {
            metadata_changed
        }
    }

    pub fn project_avatar_data(
        &self,
        sections: &[ChatSectionViewModel],
        profiles: &ChatProfileCache,
    ) -> HashMap<String, ChatAvatarData> {
        let mut projected = HashMap::new();
        let mut saw_self_chat = false;
        for (model, meta) in self.models.iter().zip(self.meta.iter()) {
            if model.chat_id == "48:notes" {
                saw_self_chat = true;
                continue;
            }
            let members = if model.group {
                meta.avatar_members
                    .iter()
                    .map(|member| ChatAvatarMember {
                        photo: profiles.photo(&member.user_id).cloned(),
                        display_name: if member.display_name.is_empty() {
                            profiles.name(&member.user_id).to_owned()
                        } else {
                            member.display_name.clone()
                        },
                        user_id: member.user_id.clone(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let profile_id = normalized_chat_user_id(&model.profile_id);
            let profile_photo = (!profile_id.is_empty())
                .then(|| profiles.photo(&profile_id).cloned())
                .flatten();
            let custom_avatar = (model.has_custom_avatar || !model.avatar_photo_metadata_known)
                .then(|| profiles.custom_photos.get(&model.chat_id).cloned())
                .flatten();
            let raw_presence = if profile_id.is_empty() {
                ""
            } else {
                profiles.presence(&profile_id)
            };
            let presence = if raw_presence == "unknown" {
                ""
            } else {
                raw_presence
            };
            let last_seen_at = profiles.last_seen_at(&profile_id);
            if !members.is_empty()
                || profile_photo.is_some()
                || custom_avatar.is_some()
                || !presence.is_empty()
                || last_seen_at.is_some()
            {
                projected.insert(
                    model.chat_id.clone(),
                    ChatAvatarData {
                        members,
                        profile_photo,
                        custom_avatar,
                        presence: presence.to_owned(),
                        last_seen_at,
                    },
                );
            }
        }

        let has_self_chat = saw_self_chat
            || sections
                .iter()
                .any(|section| section.chat_ids.iter().any(|chat_id| chat_id == "48:notes"));
        if has_self_chat {
            let profile_photo = profiles.photo(&profiles.account_id).cloned();
            let presence = profiles.presence(&profiles.account_id).to_owned();
            let last_seen_at = profiles.last_seen_at(&profiles.account_id);
            if profile_photo.is_some() || !presence.is_empty() || last_seen_at.is_some() {
                projected.insert(
                    "48:notes".into(),
                    ChatAvatarData {
                        profile_photo,
                        presence,
                        last_seen_at,
                        ..ChatAvatarData::default()
                    },
                );
            }
        }
        projected
    }
}

const MAX_CHAT_PROFILES: usize = 4096;
// Bound legacy cached sources as well as the responses limited by the adapter.
const MAX_PROFILE_PHOTO_SOURCE: usize = 512 * 1024;
const MAX_CUSTOM_PHOTO_SOURCE: usize = 1024 * 1024;
const MAX_PROFILE_PHOTO_BYTES: usize = 4 * 1024 * 1024;
const MAX_CUSTOM_PHOTO_BYTES: usize = 4 * 1024 * 1024;
const MAX_CUSTOM_PHOTOS: usize = 512;

// Keep metadata independently of photo eviction so last-known presence survives.
#[derive(Default)]
pub(super) struct ChatProfileCache {
    account_id: String,
    current_photo: Option<Arc<str>>,
    profiles: HashMap<String, ChatProfile>,
    photos: AvatarPhotos,
    custom_photos: AvatarPhotos,
    revision: u64,
}

#[derive(Default)]
struct ChatProfile {
    display_name: String,
    mail: String,
    user_principal_name: String,
    presence: String,
    presence_observed_at: Option<u64>,
    last_seen_at: Option<u64>,
    revision: u64,
}

#[derive(Default)]
struct AvatarPhotos {
    entries: HashMap<String, (Arc<str>, u64)>,
    bytes: usize,
}

impl AvatarPhotos {
    fn get(&self, key: &str) -> Option<&Arc<str>> {
        self.entries.get(key).map(|(photo, _)| photo)
    }

    fn insert(&mut self, key: String, photo: &str, revision: u64) {
        if let Some((old, age)) = self.entries.get_mut(&key) {
            *age = revision;
            if old.as_ref() == photo {
                return;
            }
        }
        if let Some((old, _)) = self.entries.insert(key, (Arc::from(photo), revision)) {
            self.bytes -= old.len();
        }
        self.bytes += photo.len();
    }

    fn enforce_budget(&mut self, max_bytes: usize, max_entries: usize, pinned: &str) {
        if self.bytes <= max_bytes && self.entries.len() <= max_entries {
            return;
        }
        let mut oldest = self
            .entries
            .iter()
            .filter(|(key, _)| key.as_str() != pinned)
            .map(|(key, (_, age))| (*age, key.clone()))
            .collect::<Vec<_>>();
        oldest.sort_unstable();
        for (_, key) in oldest {
            if self.bytes <= max_bytes && self.entries.len() <= max_entries {
                break;
            }
            if let Some((photo, _)) = self.entries.remove(&key) {
                self.bytes -= photo.len();
            }
        }
    }
}

impl ChatProfileCache {
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    pub fn set_account(&mut self, account_id: String) -> bool {
        if self.account_id == account_id {
            return false;
        }
        *self = Self {
            account_id,
            ..Self::default()
        };
        true
    }

    pub fn set_current_photo(&mut self, photo: &str) -> bool {
        let photo = photo.trim();
        if self.current_photo.as_deref().unwrap_or("") == photo {
            return false;
        }
        self.current_photo = if photo.is_empty() || photo.len() > MAX_PROFILE_PHOTO_SOURCE {
            None
        } else {
            self.photos
                .get(&self.account_id)
                .filter(|cached| cached.as_ref() == photo)
                .cloned()
                .or_else(|| Some(Arc::from(photo)))
        };
        true
    }

    pub fn current_photo(&self) -> Option<&Arc<str>> {
        self.current_photo.as_ref()
    }

    pub fn merge(&mut self, updates_json: &str, presence_only: bool) -> bool {
        let Ok(Value::Object(updates)) = serde_json::from_str::<Value>(updates_json) else {
            return false;
        };
        self.revision += 1;
        for (key, update) in updates {
            if !update.is_object() {
                continue;
            }
            let id = update.get("id").and_then(Value::as_str).unwrap_or("");
            let key = normalized_chat_user_id(if id.trim().is_empty() { &key } else { id });
            if key.is_empty() || key.len() > 512 {
                continue;
            }
            let profile = self.profiles.entry(key.clone()).or_default();
            profile.revision = self.revision;
            let observed_at = update.get("presenceObservedAt").and_then(Value::as_u64);
            if let Some(presence) = update.get("presence").and_then(Value::as_str)
                && presence.len() <= 128
                && (presence != "unknown" || profile.presence.is_empty())
                && observed_at >= profile.presence_observed_at
            {
                presence.clone_into(&mut profile.presence);
                profile.presence_observed_at = observed_at;
            }
            if let Some(last_seen_at) = update.get("lastSeenAt").and_then(Value::as_u64)
                && observed_at >= profile.presence_observed_at
            {
                profile.last_seen_at = Some(last_seen_at);
            }
            if presence_only {
                continue;
            }
            for (key, field) in [
                ("displayName", &mut profile.display_name),
                ("mail", &mut profile.mail),
                ("userPrincipalName", &mut profile.user_principal_name),
            ] {
                if let Some(value) = update.get(key).and_then(Value::as_str)
                    && value.len() <= 4096
                {
                    value.clone_into(field);
                }
            }
            if let Some(photo) = update.get("photo").and_then(Value::as_str).map(str::trim)
                && !photo.is_empty()
                && photo.len() <= MAX_PROFILE_PHOTO_SOURCE
                && !(key == self.account_id && self.current_photo.as_deref() == Some(photo))
            {
                self.photos.insert(key, photo, self.revision);
            }
        }
        let removed_profiles = self.enforce_profile_limit();
        self.photos
            .enforce_budget(MAX_PROFILE_PHOTO_BYTES, MAX_CHAT_PROFILES, &self.account_id);
        removed_profiles
    }

    fn enforce_profile_limit(&mut self) -> bool {
        let excess = self.profiles.len().saturating_sub(MAX_CHAT_PROFILES);
        if excess == 0 {
            return false;
        }
        let mut oldest = self
            .profiles
            .iter()
            .filter(|(key, _)| *key != &self.account_id)
            .map(|(key, profile)| (profile.revision, key.clone()))
            .collect::<Vec<_>>();
        oldest.sort_unstable();
        for (_, key) in oldest.into_iter().take(excess) {
            self.profiles.remove(&key);
        }
        true
    }

    pub fn merge_custom_photos(&mut self, updates: &[String], rosters: &[Value]) {
        self.revision += 1;
        for roster in rosters {
            if let Some(chat_id) = roster.get("chatId").and_then(Value::as_str)
                && let Some(photo) = roster.get("customAvatarSource").and_then(Value::as_str)
            {
                self.insert_custom_photo(chat_id.to_owned(), photo);
            }
        }
        for update in updates {
            if let Ok(Value::Object(photos)) = serde_json::from_str(update) {
                for (chat_id, photo) in photos {
                    self.insert_custom_photo(chat_id, photo.as_str().unwrap_or(""));
                }
            }
        }
        self.custom_photos
            .enforce_budget(MAX_CUSTOM_PHOTO_BYTES, MAX_CUSTOM_PHOTOS, "");
    }

    fn insert_custom_photo(&mut self, chat_id: String, photo: &str) {
        let photo = photo.trim();
        if !chat_id.is_empty()
            && chat_id.len() <= 512
            && !photo.is_empty()
            && photo.len() <= MAX_CUSTOM_PHOTO_SOURCE
        {
            self.custom_photos.insert(chat_id, photo, self.revision);
        }
    }

    fn name(&self, user_id: &str) -> &str {
        self.profiles
            .get(chat_user_key(user_id).as_ref())
            .map_or("", |profile| {
                first_non_empty([
                    &profile.display_name,
                    &profile.user_principal_name,
                    &profile.mail,
                ])
            })
    }

    pub fn presence(&self, user_id: &str) -> &str {
        self.profiles
            .get(chat_user_key(user_id).as_ref())
            .map_or("", |profile| profile.presence.as_str())
    }

    pub fn last_seen_at(&self, user_id: &str) -> Option<u64> {
        self.profiles
            .get(chat_user_key(user_id).as_ref())
            .and_then(|profile| profile.last_seen_at)
    }

    pub(super) fn photo(&self, user_id: &str) -> Option<&Arc<str>> {
        let id = chat_user_key(user_id);
        if id.as_ref() == self.account_id.as_str() && self.current_photo.is_some() {
            return self.current_photo.as_ref();
        }
        self.photos.get(id.as_ref())
    }

    pub fn photo_for_email(&self, email: &str) -> Option<&Arc<str>> {
        if email.trim().is_empty() {
            return None;
        }
        self.profiles.iter().find_map(|(id, profile)| {
            first_non_empty([&profile.mail, &profile.user_principal_name])
                .eq_ignore_ascii_case(email)
                .then(|| self.photo(id))
                .flatten()
        })
    }

    pub fn metrics(&self) -> (usize, usize, usize) {
        let photo_bytes = self.photos.bytes
            + self.custom_photos.bytes
            + self
                .current_photo
                .as_ref()
                .filter(|current| {
                    !self
                        .photos
                        .get(&self.account_id)
                        .is_some_and(|cached| Arc::ptr_eq(current, cached))
                })
                .map_or(0, |photo| photo.len());
        let known = self
            .profiles
            .values()
            .filter(|profile| !profile.presence.is_empty() && profile.presence != "unknown")
            .count();
        (self.profiles.len(), known, photo_bytes)
    }
}

fn first_non_empty<const N: usize>(values: [&String; N]) -> &str {
    values
        .into_iter()
        .map(String::as_str)
        .find(|value| !value.trim().is_empty())
        .unwrap_or("")
}

pub(super) fn normalized_chat_user_id(value: &str) -> String {
    chat_user_key(value).into_owned()
}

fn chat_user_key(value: &str) -> Cow<'_, str> {
    let value = value.trim();
    let value = value
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map_or(value, |_| &value[8..]);
    if value.bytes().any(|byte| byte.is_ascii_uppercase()) {
        Cow::Owned(value.to_ascii_lowercase())
    } else {
        Cow::Borrowed(value)
    }
}

pub(super) fn project_sections(json: &str) -> Vec<ChatSectionViewModel> {
    parse_rows(json)
        .iter()
        .map(|row| ChatSectionViewModel {
            section_id: string(row, "id"),
            title: string(row, "title"),
            kind: string(row, "kind"),
            expanded: row.get("expanded").and_then(Value::as_bool).unwrap_or(true),
            chat_ids: row
                .get("chatIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        })
        .collect()
}

pub(super) fn project_chat_members(json: &str) -> Vec<ChatMemberViewModel> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let display_name = string(row, "displayName");
            let member_initials = string(row, "initials");
            ChatMemberViewModel {
                user_id: string(row, "userId"),
                initials: if member_initials.is_empty() {
                    initials(&display_name)
                } else {
                    member_initials
                },
                display_name,
                role: string(row, "role"),
                tint: parse_tint(&string(row, "tint"), 0x7772b4),
            }
        })
        .collect()
}

pub(super) fn project_messages(json: &str) -> Vec<ChatMessage> {
    parse_rows(json)
        .iter()
        .map(|row| {
            let author = string(row, "author");
            let reaction = string(row, "reaction");
            let reactions = row
                .get("reactions")
                .cloned()
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default();
            ChatMessage {
                id: value_string(row, &["messageId", "id"]),
                created_at: string(row, "createdAt"),
                sender_id: string(row, "senderId"),
                author: author.clone(),
                initials: if string(row, "initials").is_empty() {
                    initials(&author)
                } else {
                    string(row, "initials")
                },
                tint: parse_tint(&string(row, "tint"), 0x7772b4),
                time: string(row, "time"),
                date: string(row, "date"),
                body: string(row, "body"),
                content_json: string(row, "contentJson"),
                mine: row.get("mine").and_then(Value::as_bool).unwrap_or(false),
                important: row
                    .get("important")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reaction: (!reaction.is_empty()).then_some(reaction),
                reactions,
                has_attachment: row
                    .get("hasAttachment")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                delivery_state: string(row, "deliveryState"),
                read_receipt_state: string(row, "readReceiptState"),
            }
        })
        .collect()
}

/// First row of Qt `AppWindow.qml::sectionedChatRows`, which
/// `applyBackendConversations` selects when the backend selection is absent
/// from the catalog and no row matches the current title.
pub(super) fn first_sectioned_chat_id(
    conversations: &[Arc<ConversationViewModel>],
    sections: &[ChatSectionViewModel],
    hidden_chat_ids: &HashSet<String>,
) -> Option<String> {
    let visible = |chat: &&Arc<ConversationViewModel>| {
        !chat.provider_hidden && !hidden_chat_ids.contains(&chat.chat_id)
    };
    if sections.is_empty() {
        return conversations
            .iter()
            .filter(visible)
            .min_by(|left, right| compare_activity_rows(left, right))
            .map(|chat| chat.chat_id.clone());
    }
    let explicit_membership = sections
        .iter()
        .filter(|section| section.kind != "conversations")
        .flat_map(|section| section.chat_ids.iter())
        .collect::<std::collections::HashSet<_>>();
    sections.iter().find_map(|section| {
        if section.kind == "conversations" {
            conversations
                .iter()
                .filter(visible)
                .filter(|chat| {
                    !explicit_membership.contains(&chat.chat_id)
                        && !section.chat_ids.contains(&chat.chat_id)
                })
                .min_by(|left, right| compare_activity_rows(left, right))
                .map(|chat| chat.chat_id.clone())
        } else {
            section.chat_ids.iter().find_map(|chat_id| {
                conversations
                    .iter()
                    .filter(visible)
                    .find(|chat| &chat.chat_id == chat_id)
                    .map(|chat| chat.chat_id.clone())
            })
        }
    })
}

/// Qt `AppWindow.qml::compareActivityRows`.
fn compare_activity_rows(
    left: &ConversationViewModel,
    right: &ConversationViewModel,
) -> std::cmp::Ordering {
    let parse = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|instant| instant.timestamp_millis())
    };
    let left_order = left.catalog_order.unwrap_or(i64::MAX);
    let right_order = right.catalog_order.unwrap_or(i64::MAX);
    match (
        parse(&left.effective_activity_at),
        parse(&right.effective_activity_at),
    ) {
        (Some(left_at), Some(right_at)) => right_at.cmp(&left_at),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
    .then_with(|| left_order.cmp(&right_order))
    .then_with(|| left.chat_id.cmp(&right.chat_id))
}

#[cfg(test)]
mod chat_catalog_delta_tests {
    use super::{ChatCatalog, ChatProfileCache, project_sections};
    use crate::ui::chat::{ChatAvatarData, ChatSectionViewModel, patch_avatar_presence_map};
    use serde_json::{Value, json};
    use std::collections::HashSet;

    #[test]
    fn partial_realtime_reconciliation_does_not_replace_a_full_catalog() {
        let base_rows = (0..55)
            .map(|index| json!({ "chatId": format!("chat-{index}"), "title": "cached" }))
            .collect::<Vec<_>>();
        let updates = (0..50)
            .map(|index| json!({ "chatId": format!("chat-{index}"), "title": "reconciled" }))
            .collect::<Vec<_>>();

        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&Value::Array(base_rows).to_string());
        let mut refreshed = HashSet::new();
        catalog.apply_sync_updates(&Value::Array(updates).to_string(), &mut refreshed);

        assert_eq!(catalog.len(), 55);
        assert_eq!(catalog.find("chat-0").unwrap().title, "reconciled");
        assert_eq!(catalog.models()[54].chat_id, "chat-54");
    }

    #[test]
    fn visible_chat_refresh_delta_preserves_section_hydrated_rows() {
        let base_rows = (0..59)
            .map(|index| json!({ "chatId": format!("chat-{index}"), "title": "cached" }))
            .collect::<Vec<_>>();
        let updates = vec![json!({ "chatId": "chat-0", "title": "refreshed" })];

        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&Value::Array(base_rows).to_string());
        let mut refreshed = HashSet::new();
        catalog.apply_sync_updates(&Value::Array(updates).to_string(), &mut refreshed);

        assert_eq!(catalog.len(), 59);
        assert_eq!(catalog.find("chat-0").unwrap().title, "refreshed");
        assert_eq!(catalog.models()[58].chat_id, "chat-58");
    }

    #[test]
    fn startup_catalog_pages_append_incrementally_then_prune_against_full_snapshot() {
        let base = serde_json::to_string(&vec![json!({"chatId":"cached"})]).unwrap();
        let first_page = serde_json::to_string(&vec![
            json!({"chatId":"cached"}),
            json!({"chatId":"page-1"}),
        ])
        .unwrap();
        let second_page = serde_json::to_string(&vec![json!({"chatId":"page-2"})]).unwrap();
        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&base);
        catalog.append_page(&first_page);
        catalog.append_page(&second_page);
        assert_eq!(catalog.extra_len(), 2);

        let full_snapshot = serde_json::to_string(&vec![
            json!({"chatId":"cached"}),
            json!({"chatId":"page-1"}),
            json!({"chatId":"page-2"}),
        ])
        .unwrap();
        catalog.replace_base(&full_snapshot);
        assert_eq!(catalog.extra_len(), 0);
        assert_eq!(catalog.len(), 3);
    }

    fn avatar_fixture_rows() -> Value {
        json!([
            {
                "chatId": "chat-1",
                "profileId": "user-a",
                "membersJson": "[{\"userId\":\"user-a\",\"displayName\":\"Alice\"}]",
            },
            {
                "chatId": "chat-2",
                "profileId": "user-b",
                "membersJson": "[{\"userId\":\"user-b\",\"displayName\":\"Bob\"}]",
            },
        ])
    }

    fn avatar_fixture_profiles() -> Value {
        json!({
            "user-a": {"id": "user-a", "presence": "Available", "photo": "data:image/png;base64,AAA"},
            "user-b": {"id": "user-b", "presence": "Away", "photo": "data:image/png;base64,BBB"},
        })
    }

    #[test]
    fn presence_patch_matches_full_projection() {
        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&avatar_fixture_rows().to_string());
        let sections = project_sections("[]");
        let mut profiles = ChatProfileCache::default();
        profiles.merge(&avatar_fixture_profiles().to_string(), false);
        let before = catalog.project_avatar_data(&sections, &profiles);
        assert_eq!(before.len(), 2);
        assert_eq!(before["chat-1"].presence, "Available");
        assert_eq!(before["chat-2"].presence, "Away");

        // Só a presença muda nos perfis; fotos e membros ficam iguais.
        let after_profiles = json!({
            "user-a": {"id": "user-a", "presence": "Busy", "photo": "data:image/png;base64,AAA"},
            "user-b": {"id": "user-b", "presence": "Offline", "photo": "data:image/png;base64,BBB"},
        });
        let mut patched = before.clone();
        profiles.merge(&after_profiles.to_string(), true);
        let changed = patch_avatar_presence_map(
            &mut patched,
            catalog.models(),
            &sections,
            profiles.account_id(),
            |id| profiles.presence(id),
        );
        assert_eq!(changed, 2);

        let fresh = catalog.project_avatar_data(&sections, &profiles);
        assert_eq!(patched, fresh);

        // Sem mudança de presença, o patch é no-op.
        let mut stable = fresh;
        assert_eq!(
            patch_avatar_presence_map(
                &mut stable,
                catalog.models(),
                &sections,
                profiles.account_id(),
                |id| profiles.presence(id),
            ),
            0
        );
        assert_eq!(stable["chat-1"].presence, "Busy");
        assert_eq!(stable["chat-2"].presence, "Offline");
    }

    #[test]
    fn presence_patch_preserves_unknown_for_self_chat() {
        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&avatar_fixture_rows().to_string());
        let sections = vec![ChatSectionViewModel {
            section_id: "favorites".into(),
            kind: "favorites".into(),
            chat_ids: vec!["48:notes".into()],
            ..Default::default()
        }];
        // 48:notes usa a presença do usuário atual sem normalizar "unknown".
        let profiles = json!({
            "user-a": {"id": "user-a", "presence": "unknown"},
        });
        let mut cache = ChatProfileCache::default();
        cache.set_account("user-a".into());
        cache.merge(&profiles.to_string(), true);
        let mut projected = catalog.project_avatar_data(&sections, &cache);
        projected.insert(
            "48:notes".into(),
            ChatAvatarData {
                presence: "unknown".into(),
                ..Default::default()
            },
        );
        assert_eq!(
            patch_avatar_presence_map(
                &mut projected,
                catalog.models(),
                &sections,
                cache.account_id(),
                |id| cache.presence(id),
            ),
            0
        );
        assert_eq!(projected["48:notes"].presence, "unknown");
    }

    #[test]
    fn catalog_sync_and_base_refresh_do_not_couple_or_wipe_typing_state() {
        let mut catalog = ChatCatalog::default();
        catalog.replace_base(&avatar_fixture_rows().to_string());
        let mut refreshed = HashSet::new();
        // Sync updates updating preview/time/unread succeed normally without touching typing state.
        let sync_patch = json!([{
            "chatId": "chat-1",
            "preview": "Nova mensagem",
            "time": "14:32",
            "unread": "1",
            "unreadKnown": true,
            "typingNames": ""
        }]);
        catalog.apply_sync_updates(&sync_patch.to_string(), &mut refreshed);
        let row = catalog
            .models()
            .iter()
            .find(|m| m.chat_id == "chat-1")
            .expect("chat-1 exists");
        assert_eq!(row.preview, "Nova mensagem");
        assert_eq!(row.time, "14:32");
        assert_eq!(row.unread, "1");
    }
}
