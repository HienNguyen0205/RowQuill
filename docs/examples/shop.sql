-- SQLite only. Run once in an empty demo database.
PRAGMA foreign_keys = ON;
BEGIN;

CREATE TABLE customers (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    city TEXT NOT NULL
);

CREATE TABLE products (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    price_cents INTEGER NOT NULL CHECK (price_cents > 0)
);

CREATE TABLE orders (
    id INTEGER PRIMARY KEY,
    customer_id INTEGER NOT NULL REFERENCES customers(id),
    ordered_at TEXT NOT NULL,
    status TEXT NOT NULL
);

CREATE TABLE order_items (
    order_id INTEGER REFERENCES orders(id),
    product_id INTEGER REFERENCES products(id),
    quantity INTEGER NOT NULL,
    PRIMARY KEY (order_id, product_id)
);

INSERT INTO customers VALUES
    (1, 'Mai Nguyen', 'Hanoi'), (2, 'Theo Kim', 'Seoul'),
    (3, 'Lina Costa', 'Lisbon'), (4, 'Otto Berg', 'Oslo'),
    (5, 'Sam Rivera', 'Madrid'), (6, 'Aki Sato', 'Tokyo'),
    (7, 'Ada Tran', 'Da Nang'), (8, 'Luca Rossi', 'Milan'),
    (9, 'Nora Wu', 'Taipei'), (10, 'Eli Martin', 'Paris'),
    (11, 'An Le', 'Hue'), (12, 'Nina Shah', 'Mumbai');

INSERT INTO products VALUES
    (1, 'Sketchbook', 1650), (2, 'Fountain pen', 4200),
    (3, 'Ink refill', 750), (4, 'Notebook', 1250),
    (5, 'Desk pad', 2400), (6, 'Pencil case', 1875);

WITH RECURSIVE series(n) AS (
    SELECT 1 UNION ALL SELECT n + 1 FROM series WHERE n < 96
)
INSERT INTO orders
SELECT 1000 + n, 1 + (n * 7) % 12,
       date('2026-01-01', '+' || (n - 1) || ' days'),
       CASE WHEN n % 7 = 0 THEN 'pending' ELSE 'paid' END
FROM series;

INSERT INTO order_items
SELECT id, 1 + (id / 4) % 6, 1 + (id * 7) % 5 FROM orders;

CREATE VIEW order_totals AS
SELECT o.id, o.customer_id, o.ordered_at, o.status,
       SUM(i.quantity * p.price_cents) AS total_cents
FROM orders AS o
JOIN order_items AS i ON i.order_id = o.id
JOIN products AS p ON p.id = i.product_id
GROUP BY o.id;

COMMIT;
