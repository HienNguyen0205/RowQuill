SELECT
    c.name AS customer,
    c.city,
    COUNT(*) AS orders,
    SUM(o.total_cents) / 100.0 AS revenue,
    MAX(o.ordered_at) AS last_order
FROM customers AS c
JOIN order_totals AS o ON o.customer_id = c.id
WHERE o.status = 'paid'
GROUP BY c.id, c.name, c.city
ORDER BY revenue DESC, c.id;
