-- Round 13: editable project identity beyond the title. Existing projects get
-- empty author/description values. / 第 13 轮：项目标题之外可编辑的作者与简介；
-- 既有项目默认为空。

ALTER TABLE projects ADD COLUMN author TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN description TEXT NOT NULL DEFAULT '';
