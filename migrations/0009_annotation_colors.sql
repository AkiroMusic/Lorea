-- Step 2 polish: annotation colors. Existing notes default to yellow.
-- / Step 2 打磨：批注颜色。既有批注默认黄色。

ALTER TABLE annotations ADD COLUMN color TEXT NOT NULL DEFAULT 'yellow'
    CHECK (color IN ('yellow', 'green', 'blue', 'pink'));

CREATE INDEX idx_annotations_color ON annotations(document_id, color);
