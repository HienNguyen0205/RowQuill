-- Run in a disposable RowQuill acceptance database.
CREATE SCHEMA IF NOT EXISTS rowquill_demo;
CREATE TABLE IF NOT EXISTS rowquill_demo.orders (
    id bigint PRIMARY KEY,
    customer text NOT NULL,
    total numeric(18, 2),
    note text
);
INSERT INTO rowquill_demo.orders (id, customer, total, note) VALUES
    (1, 'Đà Nẵng', 19.50, ''),
    (2, 'Hà Nội', NULL, E'first line\nsecond line'),
    (9223372036854775807, 'Sài Gòn', 1200.00, '=1+1')
ON CONFLICT (id) DO NOTHING;
CREATE OR REPLACE VIEW rowquill_demo.order_summary AS SELECT customer, count(*) AS orders FROM rowquill_demo.orders GROUP BY customer;

CREATE TABLE IF NOT EXISTS rowquill_demo.order_lines (
    order_id bigint NOT NULL REFERENCES rowquill_demo.orders(id),
    line_no integer NOT NULL,
    note text NOT NULL,
    PRIMARY KEY (order_id, line_no)
);
INSERT INTO rowquill_demo.order_lines VALUES (1, 1, 'First line'), (1, 2, 'Second line')
ON CONFLICT (order_id, line_no) DO UPDATE SET note = excluded.note;
