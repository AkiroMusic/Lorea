//! Text transactions and durable anchors, without UI or persistence dependencies.
//!
//! All ranges are UTF-8 byte offsets into the current document. Edits are sequential:
//! each edit names the revision produced by the preceding edit. Boundary insertions
//! are excluded; internal insertions are included. Full coverage takes precedence
//! over endpoint affinity. Detached ranges are zero-width navigation tombstones;
//! `NeedsReview` ranges are suggestions, not confirmed entity hits.
//!
//! Undo groups coalesce consecutive edits with the same ID. Undo/redo increments the
//! revision, maps anchors added later, and restores recorded states only for IDs that
//! still exist. IDs cannot be reused in a document session. Annotation bodies live
//! outside this crate and are never part of text history. Only committed IME edits
//! belong here; adapters handle composition, LF import conversion and grapheme-aware
//! cursor movement. This core neither normalizes Unicode nor guesses new bindings.
//!
//! 无 UI / 存储依赖的文本事务与锚点内核。所有范围使用当前 revision 的 UTF-8
//! 字节半开区间，连续编辑必须逐步提交。边界插入排除，内部插入纳入；完整覆盖
//! 优先于边界规则。失联范围仅作导航，待审范围不算确认命中。撤销重做只恢复仍存在
//! 的 ID，不恢复已删除锚点，不触及批注内容。适配层负责 IME、LF 导入和字素边界。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub String);
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}
string_id!(DocumentId);
string_id!(AnchorId);
string_id!(UndoGroupId);

pub type Revision = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorPurpose {
    Annotation,
    ExcerptSource,
    EntityName,
    ParagraphAssociation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorStatus {
    Attached,
    Modified,
    Detached,
    NeedsReview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchorState {
    /// A zero-width tombstone when detached; otherwise a nonempty range.
    pub range_utf8: Range<usize>,
    pub status: AnchorStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub id: AnchorId,
    pub document_id: DocumentId,
    pub revision: Revision,
    pub purpose: AnchorPurpose,
    /// Immutable evidence captured when this anchor was created.
    pub quote: String,
    pub prefix: String,
    pub suffix: String,
    pub state: AnchorState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditOrigin {
    Input,
    ImeCommit,
    Paste,
    ExcerptInsertion,
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub document_id: DocumentId,
    pub base_revision: Revision,
    pub range_utf8: Range<usize>,
    pub inserted: String,
    pub origin: EditOrigin,
    pub undo_group: UndoGroupId,
}

impl TextEdit {
    /// Strictly decode external UTF-8 before it can enter a transaction.
    /// 严格解码外部 UTF-8；非法编码不能进入事务。
    pub fn from_utf8(
        document_id: DocumentId,
        base_revision: Revision,
        range_utf8: Range<usize>,
        inserted: &[u8],
        origin: EditOrigin,
        undo_group: UndoGroupId,
    ) -> Result<Self, CoreError> {
        Ok(Self {
            document_id,
            base_revision,
            range_utf8,
            inserted: std::str::from_utf8(inserted)
                .map_err(|_| CoreError::InvalidUtf8)?
                .to_owned(),
            origin,
            undo_group,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreError {
    WrongDocument,
    StaleRevision {
        expected: Revision,
        actual: Revision,
    },
    InvalidRange,
    InvalidUtf8Boundary,
    InvalidUtf8,
    InvalidUtf16Boundary,
    EmptyAnchor,
    AnchorQuoteMismatch,
    AnchorIdAlreadyUsed,
    UnknownAnchor,
    RevisionOverflow,
    OffsetOverflow,
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongDocument => f.write_str("edit belongs to another document"),
            Self::StaleRevision { expected, actual } => {
                write!(f, "revision mismatch: expected {expected}, got {actual}")
            }
            Self::InvalidRange => f.write_str("range is reversed or outside the text"),
            Self::InvalidUtf8Boundary => f.write_str("offset splits a UTF-8 scalar"),
            Self::InvalidUtf8 => f.write_str("inserted bytes are not valid UTF-8"),
            Self::InvalidUtf16Boundary => f.write_str("offset splits a UTF-16 surrogate pair"),
            Self::EmptyAnchor => f.write_str("an attached anchor must be nonempty"),
            Self::AnchorQuoteMismatch => {
                f.write_str("attached anchor quote does not match its range")
            }
            Self::AnchorIdAlreadyUsed => {
                f.write_str("anchor ID was already used in this document session")
            }
            Self::UnknownAnchor => f.write_str("anchor ID does not exist in this document"),
            Self::RevisionOverflow => f.write_str("revision exhausted"),
            Self::OffsetOverflow => f.write_str("text offset overflow"),
        }
    }
}
impl std::error::Error for CoreError {}

pub fn validate_range(text: &str, range: &Range<usize>) -> Result<(), CoreError> {
    if range.start > range.end || range.end > text.len() {
        return Err(CoreError::InvalidRange);
    }
    if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
        return Err(CoreError::InvalidUtf8Boundary);
    }
    Ok(())
}

/// Convert a scalar boundary, never a byte inside a UTF-8 sequence.
/// 转换 Unicode 标量边界；拒绝 UTF-8 编码内部位置。
pub fn utf8_to_utf16(text: &str, offset: usize) -> Result<usize, CoreError> {
    validate_range(text, &(offset..offset))?;
    Ok(text[..offset].encode_utf16().count())
}

/// Reject offsets between the two code units of a surrogate pair.
/// 拒绝代理对两个 UTF-16 单元之间的位置。
pub fn utf16_to_utf8(text: &str, offset: usize) -> Result<usize, CoreError> {
    let mut units = 0;
    for (byte, scalar) in text.char_indices() {
        if units == offset {
            return Ok(byte);
        }
        units += scalar.len_utf16();
        if units > offset {
            return Err(CoreError::InvalidUtf16Boundary);
        }
    }
    if units == offset {
        Ok(text.len())
    } else {
        Err(CoreError::InvalidRange)
    }
}

fn shift(position: usize, old_end: usize, new_end: usize) -> usize {
    // Called only for positions at/after old_end in validated ranges.
    new_end + (position - old_end)
}

/// Pure mapping contract. Validate both source ranges before computing any result.
/// 纯范围映射：先校验原文范围。非空完整覆盖优先，失联锚点不自动重新附着。
pub fn map_anchor(
    text: &str,
    state: &AnchorState,
    purpose: AnchorPurpose,
    replaced: Range<usize>,
    inserted: &str,
) -> Result<AnchorState, CoreError> {
    validate_range(text, &replaced)?;
    validate_range(text, &state.range_utf8)?;
    if state.status != AnchorStatus::Detached && state.range_utf8.is_empty() {
        return Err(CoreError::EmptyAnchor);
    }
    text.len()
        .checked_sub(replaced.len())
        .and_then(|n| n.checked_add(inserted.len()))
        .ok_or(CoreError::OffsetOverflow)?;
    Ok(map_validated(state, purpose, &replaced, inserted.len()))
}

fn map_validated(
    state: &AnchorState,
    purpose: AnchorPurpose,
    edit: &Range<usize>,
    m: usize,
) -> AnchorState {
    let (a, b) = (edit.start, edit.end);
    let (s, e) = (state.range_utf8.start, state.range_utf8.end);
    let new_end = a + m;
    if state.status == AnchorStatus::Detached {
        let position = if s < a {
            s
        } else if s >= b {
            shift(s, b, new_end)
        } else {
            a
        };
        return AnchorState {
            range_utf8: position..position,
            status: AnchorStatus::Detached,
        };
    }
    let unchanged = |range_utf8| AnchorState {
        range_utf8,
        status: state.status,
    };
    if a == b {
        if a <= s {
            return unchanged((s + m)..(e + m));
        }
        if a >= e {
            return unchanged(s..e);
        }
        if m == 0 {
            return state.clone();
        }
        return AnchorState {
            range_utf8: s..(e + m),
            status: changed_status(state.status, purpose),
        };
    }
    if b <= s {
        return unchanged(shift(s, b, new_end)..shift(e, b, new_end));
    }
    if a >= e {
        return state.clone();
    }
    // Full coverage must be evaluated before the two partial-overlap cases.
    if a <= s && b >= e {
        return if m == 0 {
            AnchorState {
                range_utf8: a..a,
                status: AnchorStatus::Detached,
            }
        } else {
            AnchorState {
                range_utf8: a..new_end,
                status: AnchorStatus::NeedsReview,
            }
        };
    }
    AnchorState {
        range_utf8: s.min(a)..if e > b { shift(e, b, new_end) } else { new_end },
        status: changed_status(state.status, purpose),
    }
}

fn changed_status(previous: AnchorStatus, purpose: AnchorPurpose) -> AnchorStatus {
    if previous == AnchorStatus::NeedsReview || purpose == AnchorPurpose::EntityName {
        AnchorStatus::NeedsReview
    } else {
        AnchorStatus::Modified
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchorChange {
    pub id: AnchorId,
    /// Binding generation of the anchor when this change was recorded.
    pub generation: u64,
    pub before: AnchorState,
    pub after: AnchorState,
}

/// One committed operation; text history contains no annotation bodies.
/// 单次已提交操作；历史不含批注正文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditRecord {
    pub edit: TextEdit,
    pub resulting_revision: Revision,
    pub removed: String,
    pub anchors: Vec<AnchorChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoGroup {
    id: UndoGroupId,
    records: Vec<EditRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSnapshot {
    pub id: DocumentId,
    pub revision: Revision,
    pub text: String,
    pub anchors: Vec<Anchor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    id: DocumentId,
    revision: Revision,
    text: String,
    anchors: BTreeMap<AnchorId, Anchor>,
    used_anchor_ids: BTreeSet<AnchorId>,
    /// Monotonic per-anchor counter, bumped whenever the binding is replaced
    /// wholesale; history records capture it to skip stale exact restorations.
    binding_generations: BTreeMap<AnchorId, u64>,
    undo: Vec<UndoGroup>,
    redo: Vec<UndoGroup>,
}

impl Document {
    pub fn new(id: DocumentId, text: String) -> Self {
        Self {
            id,
            revision: 0,
            text,
            anchors: BTreeMap::new(),
            used_anchor_ids: BTreeSet::new(),
            binding_generations: BTreeMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }
    pub fn id(&self) -> &DocumentId {
        &self.id
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn anchor(&self, id: &AnchorId) -> Option<&Anchor> {
        self.anchors.get(id)
    }
    pub fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.anchors.values()
    }
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            id: self.id.clone(),
            revision: self.revision,
            text: self.text.clone(),
            anchors: self.anchors.values().cloned().collect(),
        }
    }

    /// Current binding generation of an anchor; IDs without a record start at
    /// zero. / 锚点当前绑定代数；无记录的 ID 从零开始。
    fn generation_of(&self, id: &AnchorId) -> u64 {
        *self.binding_generations.get(id).unwrap_or(&0)
    }

    fn check_revision(&self, actual: Revision) -> Result<Revision, CoreError> {
        if actual != self.revision {
            return Err(CoreError::StaleRevision {
                expected: self.revision,
                actual,
            });
        }
        self.revision
            .checked_add(1)
            .ok_or(CoreError::RevisionOverflow)
    }

    /// Capture evidence from the current text. `context` encloses the selection;
    /// adapters choose its ends at approximately 32–64 graphemes per side.
    /// 从当前正文捕获证据；适配层选择两侧约 32–64 字素的上下文边界。
    pub fn add_anchor(
        &mut self,
        id: AnchorId,
        base_revision: Revision,
        purpose: AnchorPurpose,
        range: Range<usize>,
        context: Range<usize>,
    ) -> Result<(), CoreError> {
        if base_revision != self.revision {
            return Err(CoreError::StaleRevision {
                expected: self.revision,
                actual: base_revision,
            });
        }
        validate_range(&self.text, &range)?;
        validate_range(&self.text, &context)?;
        if range.is_empty() {
            return Err(CoreError::EmptyAnchor);
        }
        if context.start > range.start || context.end < range.end {
            return Err(CoreError::InvalidRange);
        }
        if self.used_anchor_ids.contains(&id) {
            return Err(CoreError::AnchorIdAlreadyUsed);
        }
        let anchor = Anchor {
            id: id.clone(),
            document_id: self.id.clone(),
            revision: self.revision,
            purpose,
            quote: self.text[range.clone()].to_owned(),
            prefix: self.text[context.start..range.start].to_owned(),
            suffix: self.text[range.end..context.end].to_owned(),
            state: AnchorState {
                range_utf8: range,
                status: AnchorStatus::Attached,
            },
        };
        self.used_anchor_ids.insert(id.clone());
        self.anchors.insert(id, anchor);
        Ok(())
    }

    /// Re-anchor an existing annotation to a new selection, recapturing its
    /// evidence. The anchor identity survives so annotation rows keep their
    /// reference; no revision is consumed because the text did not change.
    /// / 把已有批注重新绑定到新选区并重采证据。锚点身份保留，批注行引用不变；
    /// 正文未变，因此不消耗 revision。
    pub fn rebind_anchor(
        &mut self,
        id: &AnchorId,
        range: Range<usize>,
        context: Range<usize>,
    ) -> Result<(), CoreError> {
        validate_range(&self.text, &range)?;
        validate_range(&self.text, &context)?;
        if range.is_empty() {
            return Err(CoreError::EmptyAnchor);
        }
        if context.start > range.start || context.end < range.end {
            return Err(CoreError::InvalidRange);
        }
        let Some(anchor) = self.anchors.get_mut(id) else {
            return Err(CoreError::UnknownAnchor);
        };
        // A rebind replaces the anchor's immutable evidence, so history records
        // from earlier generations must not restore this anchor's exact state.
        // / 重绑替换锚点的不可变证据，旧代会话记录不得精确恢复该锚点状态。
        *self.binding_generations.entry(id.clone()).or_insert(0) += 1;
        anchor.quote = self.text[range.clone()].to_owned();
        anchor.prefix = self.text[context.start..range.start].to_owned();
        anchor.suffix = self.text[range.end..context.end].to_owned();
        anchor.revision = self.revision;
        anchor.state = AnchorState {
            range_utf8: range,
            status: AnchorStatus::Attached,
        };
        Ok(())
    }

    /// Restore immutable evidence and mapped state into the current session.
    /// 恢复不可变证据与映射状态；调用方将 revision 转换为当前会话版本。
    pub fn restore_anchor(&mut self, anchor: Anchor) -> Result<(), CoreError> {
        if anchor.document_id != self.id {
            return Err(CoreError::WrongDocument);
        }
        if anchor.revision != self.revision {
            return Err(CoreError::StaleRevision {
                expected: self.revision,
                actual: anchor.revision,
            });
        }
        validate_range(&self.text, &anchor.state.range_utf8)?;
        if anchor.state.status == AnchorStatus::Detached {
            if !anchor.state.range_utf8.is_empty() {
                return Err(CoreError::InvalidRange);
            }
        } else if anchor.state.range_utf8.is_empty() {
            return Err(CoreError::EmptyAnchor);
        }
        if anchor.state.status == AnchorStatus::Attached
            && self.text[anchor.state.range_utf8.clone()] != anchor.quote
        {
            return Err(CoreError::AnchorQuoteMismatch);
        }
        if self.used_anchor_ids.contains(&anchor.id) {
            return Err(CoreError::AnchorIdAlreadyUsed);
        }
        // Restoring replaces the anchor wholesale, so stale session records
        // must not override it. / 恢复整体替换锚点，过期会话记录不得覆盖当前绑定。
        *self
            .binding_generations
            .entry(anchor.id.clone())
            .or_insert(0) += 1;
        self.used_anchor_ids.insert(anchor.id.clone());
        self.anchors.insert(anchor.id.clone(), anchor);
        Ok(())
    }

    pub fn remove_anchor(&mut self, id: &AnchorId) -> Option<Anchor> {
        self.anchors.remove(id)
    }

    /// Replaces the state/evidence of an anchor that already exists in this
    /// session. Used by history restore: the annotation identity survives, so
    /// the "never reuse an ID" creation guard must not block the update.
    /// / 替换本会话中已存在锚点的状态与证据。历史恢复时批注身份保留，创建期的
    /// “ID 不可复用”保护不应阻止更新。
    pub fn replace_anchor(&mut self, anchor: Anchor) -> Result<(), CoreError> {
        if anchor.document_id != self.id {
            return Err(CoreError::WrongDocument);
        }
        if !self.anchors.contains_key(&anchor.id) {
            return Err(CoreError::UnknownAnchor);
        }
        validate_range(&self.text, &anchor.state.range_utf8)?;
        if anchor.state.status == AnchorStatus::Detached {
            if !anchor.state.range_utf8.is_empty() {
                return Err(CoreError::InvalidRange);
            }
        } else if anchor.state.range_utf8.is_empty() {
            return Err(CoreError::EmptyAnchor);
        }
        if anchor.state.status == AnchorStatus::Attached
            && self.text[anchor.state.range_utf8.clone()] != anchor.quote
        {
            return Err(CoreError::AnchorQuoteMismatch);
        }
        self.anchors.insert(anchor.id.clone(), anchor);
        Ok(())
    }

    /// Commit one revision-relative edit atomically after validation. An explicit
    /// empty edit is still a committed transaction and increments the revision.
    /// 校验通过后原子提交；显式空编辑也计为一次已提交事务并递增 revision。
    pub fn apply_edit(&mut self, edit: TextEdit) -> Result<EditRecord, CoreError> {
        if edit.document_id != self.id {
            return Err(CoreError::WrongDocument);
        }
        let revision = self.check_revision(edit.base_revision)?;
        validate_range(&self.text, &edit.range_utf8)?;
        self.text
            .len()
            .checked_sub(edit.range_utf8.len())
            .and_then(|n| n.checked_add(edit.inserted.len()))
            .ok_or(CoreError::OffsetOverflow)?;
        let removed = self.text[edit.range_utf8.clone()].to_owned();
        // Generations are read before the mutable anchor loop: `generation_of`
        // borrows all of `self`, so it cannot run while `self.anchors` is
        // mutably borrowed. / 可变循环前先读取代数，避免借用冲突。
        let generations: BTreeMap<AnchorId, u64> = self
            .anchors
            .keys()
            .map(|id| (id.clone(), self.generation_of(id)))
            .collect();
        let mut changes = Vec::new();
        for anchor in self.anchors.values_mut() {
            let before = anchor.state.clone();
            anchor.state = map_validated(
                &before,
                anchor.purpose,
                &edit.range_utf8,
                edit.inserted.len(),
            );
            anchor.revision = revision;
            if before != anchor.state {
                changes.push(AnchorChange {
                    id: anchor.id.clone(),
                    generation: generations[&anchor.id],
                    before,
                    after: anchor.state.clone(),
                });
            }
        }
        self.text
            .replace_range(edit.range_utf8.clone(), &edit.inserted);
        self.revision = revision;
        let record = EditRecord {
            edit,
            resulting_revision: revision,
            removed,
            anchors: changes,
        };
        self.redo.clear();
        if self
            .undo
            .last()
            .is_some_and(|group| group.id == record.edit.undo_group)
        {
            self.undo.last_mut().unwrap().records.push(record.clone());
        } else {
            self.undo.push(UndoGroup {
                id: record.edit.undo_group.clone(),
                records: vec![record.clone()],
            });
        }
        Ok(record)
    }

    pub fn undo(&mut self, base_revision: Revision) -> Result<Option<UndoGroupId>, CoreError> {
        self.replay(base_revision, false)
    }
    pub fn redo(&mut self, base_revision: Revision) -> Result<Option<UndoGroupId>, CoreError> {
        self.replay(base_revision, true)
    }

    fn replay(
        &mut self,
        base_revision: Revision,
        forward: bool,
    ) -> Result<Option<UndoGroupId>, CoreError> {
        let revision = self.check_revision(base_revision)?;
        let source = if forward {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some(group) = source.pop() else {
            return Ok(None);
        };
        if forward {
            for record in &group.records {
                self.replay_record(record, true, revision);
            }
        } else {
            for record in group.records.iter().rev() {
                self.replay_record(record, false, revision);
            }
        }
        self.revision = revision;
        let id = group.id.clone();
        if forward {
            self.undo.push(group);
        } else {
            self.redo.push(group);
        }
        Ok(Some(id))
    }

    fn replay_record(&mut self, record: &EditRecord, forward: bool, revision: Revision) {
        let start = record.edit.range_utf8.start;
        let (range, inserted) = if forward {
            (
                record.edit.range_utf8.clone(),
                record.edit.inserted.as_str(),
            )
        } else {
            (
                start..start + record.edit.inserted.len(),
                record.removed.as_str(),
            )
        };
        // Map all live anchors, including those created after this history record.
        for anchor in self.anchors.values_mut() {
            anchor.state = map_validated(&anchor.state, anchor.purpose, &range, inserted.len());
            anchor.revision = revision;
        }
        for change in &record.anchors {
            // Stale binding generation: the anchor was rebound after this
            // record; keep positional mapping instead of exact restoration.
            if change.generation != self.generation_of(&change.id) {
                continue;
            }
            if let Some(anchor) = self.anchors.get_mut(&change.id) {
                anchor.state = if forward {
                    change.after.clone()
                } else {
                    change.before.clone()
                };
            }
        }
        self.text.replace_range(range, inserted);
    }
}

#[cfg(test)]
mod tests;
