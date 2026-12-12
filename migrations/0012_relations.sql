-- Step 3A: one authoritative relation store. Relation types carry a forward
-- and inverse label; symmetric types store a single row with the smaller
-- entity id first, so a friendship never exists twice. Relations can cite one
-- explicit prose link as evidence without owning the anchor themselves.
-- / Step 3A：唯一关系数据源。关系类型带正向与反向称谓；对称类型只存一行且
-- 小 ID 在前，避免同一条友情存两份。关系可引用一条正文显式链接作为证据，
-- 但本身不拥有锚点。

CREATE TABLE relation_types (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    label TEXT NOT NULL CHECK (length(label) > 0),
    inverse_label TEXT NOT NULL CHECK (length(inverse_label) > 0),
    symmetric INTEGER NOT NULL DEFAULT 0 CHECK (symmetric IN (0, 1)),
    builtin INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0, 1)),
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0)
) STRICT;

INSERT INTO relation_types (id, label, inverse_label, symmetric, builtin, sort_order) VALUES
    ('parent_child', '父母', '子女', 0, 1, 10),
    ('sibling', '兄弟姐妹', '兄弟姐妹', 1, 1, 20),
    ('spouse', '配偶', '配偶', 1, 1, 30),
    ('lover', '恋人', '恋人', 1, 1, 40),
    ('friend', '朋友', '朋友', 1, 1, 50),
    ('ally', '盟友', '盟友', 1, 1, 60),
    ('enemy', '敌对', '敌对', 1, 1, 70),
    ('mentor_student', '师父', '徒弟', 0, 1, 80),
    ('superior_subordinate', '上级', '下级', 0, 1, 90),
    ('member_of', '成员', '成员含', 0, 1, 100);

CREATE TABLE relations (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    type_id TEXT NOT NULL REFERENCES relation_types(id),
    from_entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    to_entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    note TEXT NOT NULL DEFAULT '',
    -- Optional prose evidence. The link row owns document/anchor; deleting the
    -- chapter or document detaches evidence but keeps the relation.
    -- / 可选正文证据：链接行拥有文档与锚点；删除章节只解除证据，不删除关系。
    evidence_link_id TEXT REFERENCES entity_links(id) ON DELETE SET NULL,
    evidence_quote TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    CHECK (from_entity_id <> to_entity_id)
) STRICT;

CREATE UNIQUE INDEX idx_relations_triple ON relations(type_id, from_entity_id, to_entity_id);
CREATE INDEX idx_relations_from ON relations(from_entity_id, type_id, id);
CREATE INDEX idx_relations_to ON relations(to_entity_id, type_id, id);
CREATE INDEX idx_relations_evidence ON relations(evidence_link_id);

-- Symmetric relations keep one canonical row: the smaller entity id is the
-- source. The store sorts before writing; the trigger also guards direct SQL.
-- / 对称关系只保留规范行：较小 ID 为起点；存储层写入前排序，触发器防止直接 SQL 绕过。
CREATE TRIGGER relations_symmetric_canonical_insert
BEFORE INSERT ON relations
WHEN (SELECT symmetric FROM relation_types WHERE id = NEW.type_id) = 1
 AND NEW.from_entity_id > NEW.to_entity_id
BEGIN
    SELECT RAISE(ABORT, 'symmetric relation stores the smaller entity id first');
END;

CREATE TRIGGER relations_symmetric_canonical_update
BEFORE UPDATE OF type_id, from_entity_id, to_entity_id ON relations
WHEN (SELECT symmetric FROM relation_types WHERE id = NEW.type_id) = 1
 AND NEW.from_entity_id > NEW.to_entity_id
BEGIN
    SELECT RAISE(ABORT, 'symmetric relation stores the smaller entity id first');
END;

-- Persistent graph pins: an author-placed node position that layout must keep.
-- / 关系图持久图钉：作者放置的节点位置，布局必须保持。
CREATE TABLE graph_pins (
    entity_id TEXT PRIMARY KEY NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    x REAL NOT NULL,
    y REAL NOT NULL,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
) STRICT;
