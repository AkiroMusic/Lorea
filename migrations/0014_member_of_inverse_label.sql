-- Data fix: the builtin member_of type was seeded (0012) with the truncated
-- inverse label 成员含, which the UI renders as-is; applied databases keep the
-- old row, so it is corrected in place and any other label stays untouched.
-- / 数据修正：内置 member_of 在 0012 播下的反向称谓"成员含"是残缺措辞，且被 UI
-- 原样渲染；存量库仍持有旧行，故在此就地修正，其他称谓保持不动。

UPDATE relation_types SET inverse_label = '所属组织'
WHERE id = 'member_of' AND inverse_label = '成员含';
