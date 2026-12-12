-- Step 2 storage: lore entities, typed fields, aliases, tags, sharing images,
-- explicit text links, mention candidates and index state. Content ranges use
-- the same UTF-8 anchors as prose; entity names are UUID identities, never
-- display strings. / Step 2 存储：设定词条、类型字段、别名、标签、共享图片、
-- 显式正文链接、候选与索引状态；范围沿用正文的 UTF-8 锚点，词条以 UUID 为身份，
-- 不以显示名为身份。

CREATE TABLE entities (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    kind TEXT NOT NULL CHECK (kind IN ('Person', 'Place', 'Organization', 'Item', 'Event', 'Concept')),
    name TEXT NOT NULL CHECK (length(name) > 0),
    intro_document_id TEXT NOT NULL UNIQUE REFERENCES documents(id),
    deleted_at INTEGER CHECK (deleted_at IS NULL OR deleted_at >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
) STRICT;

CREATE INDEX idx_entities_kind_name ON entities(kind, name, id);

CREATE TABLE entity_aliases (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    alias TEXT NOT NULL CHECK (length(alias) > 0),
    match_policy TEXT NOT NULL DEFAULT 'Exact' CHECK (match_policy IN ('Exact', 'WordBoundary')),
    UNIQUE (entity_id, alias)
) STRICT;

CREATE INDEX idx_entity_aliases_alias ON entity_aliases(alias);

CREATE TABLE tags (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    name TEXT NOT NULL UNIQUE CHECK (length(name) > 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

CREATE TABLE entity_tags (
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (entity_id, tag_id)
) STRICT;

CREATE TABLE field_definitions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('Person', 'Place', 'Organization', 'Item', 'Event', 'Concept')),
    key TEXT NOT NULL CHECK (length(key) > 0),
    label TEXT NOT NULL CHECK (length(label) > 0),
    value_type TEXT NOT NULL CHECK (value_type IN ('Text', 'Number', 'Enum', 'EntityLink', 'EntityLinks')),
    validation_json TEXT NOT NULL DEFAULT '{}',
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    UNIQUE (entity_kind, key)
) STRICT;

CREATE TABLE entity_field_values (
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    field_id TEXT NOT NULL REFERENCES field_definitions(id) ON DELETE CASCADE,
    value_json TEXT NOT NULL,
    PRIMARY KEY (entity_id, field_id)
) STRICT;

CREATE TABLE entity_field_links (
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    field_id TEXT NOT NULL REFERENCES field_definitions(id) ON DELETE CASCADE,
    target_id TEXT NOT NULL REFERENCES entities(id),
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    PRIMARY KEY (entity_id, field_id, target_id)
) STRICT;

CREATE TABLE entity_images (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL REFERENCES assets(id),
    caption TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0)
) STRICT;

CREATE INDEX idx_entity_images_entity ON entity_images(entity_id, sort_order, id);

CREATE TABLE entity_links (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    anchor_id TEXT NOT NULL CHECK (length(anchor_id) > 0),
    target_entity_id TEXT NOT NULL REFERENCES entities(id),
    origin TEXT NOT NULL CHECK (origin IN ('Explicit', 'ManualParagraph')),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (document_id, anchor_id, target_entity_id)
) STRICT;

CREATE INDEX idx_entity_links_target ON entity_links(target_entity_id, document_id);

CREATE TABLE mention_candidates (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    start_byte INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte INTEGER NOT NULL CHECK (end_byte >= start_byte),
    entity_id TEXT NOT NULL REFERENCES entities(id),
    matcher_version TEXT NOT NULL CHECK (length(matcher_version) > 0),
    ignored INTEGER NOT NULL DEFAULT 0 CHECK (ignored IN (0, 1)),
    UNIQUE (document_id, start_byte, end_byte, entity_id, matcher_version)
) STRICT;

CREATE INDEX idx_mention_candidates_document ON mention_candidates(document_id, revision);

CREATE TABLE index_state (
    document_id TEXT PRIMARY KEY NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    matcher_version TEXT NOT NULL CHECK (length(matcher_version) > 0)
) STRICT;

-- Built-in field definitions per entity kind (plan §3.6). Keys are stable;
-- labels are display text. / 六类内置字段定义（计划 §3.6）；key 稳定，label 仅显示。
INSERT INTO field_definitions (id, entity_kind, key, label, value_type, sort_order) VALUES
    ('person.identity', 'Person', 'identity', '身份', 'Text', 1),
    ('person.appearance', 'Person', 'appearance', '外貌', 'Text', 2),
    ('person.personality', 'Person', 'personality', '性格', 'Text', 3),
    ('person.motivation', 'Person', 'motivation', '动机', 'Text', 4),
    ('person.birth', 'Person', 'birth', '出生信息', 'Text', 5),
    ('person.status', 'Person', 'status', '状态', 'Text', 6),
    ('place.region', 'Place', 'region', '所属地区', 'Text', 1),
    ('place.environment', 'Place', 'environment', '环境', 'Text', 2),
    ('place.purpose', 'Place', 'purpose', '用途', 'Text', 3),
    ('place.features', 'Place', 'features', '特征', 'Text', 4),
    ('organization.purpose', 'Organization', 'purpose', '宗旨', 'Text', 1),
    ('organization.faction', 'Organization', 'faction', '所属阵营', 'Text', 2),
    ('organization.members', 'Organization', 'members', '成员说明', 'Text', 3),
    ('organization.region', 'Organization', 'region', '活动区域', 'Text', 4),
    ('item.category', 'Item', 'category', '类别', 'Text', 1),
    ('item.owner', 'Item', 'owner', '持有者', 'EntityLink', 2),
    ('item.traits', 'Item', 'traits', '特性', 'Text', 3),
    ('item.limits', 'Item', 'limits', '限制', 'Text', 4),
    ('event.summary', 'Event', 'summary', '摘要', 'Text', 1),
    ('event.time', 'Event', 'time', '故事时间', 'Text', 2),
    ('event.participants', 'Event', 'participants', '参与者', 'EntityLinks', 3),
    ('event.location', 'Event', 'location', '发生地点', 'EntityLink', 4),
    ('concept.definition', 'Concept', 'definition', '定义', 'Text', 1),
    ('concept.rules', 'Concept', 'rules', '规则', 'Text', 2),
    ('concept.scope', 'Concept', 'scope', '适用范围', 'Text', 3),
    ('concept.exception', 'Concept', 'exception', '例外', 'Text', 4);
