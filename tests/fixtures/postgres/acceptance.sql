-- Run in a disposable Rowquill acceptance database.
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
