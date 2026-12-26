SELECT row_number AS id,
       concat('customer-', row_number % 117) AS customer,
       row_number % 5 AS region,
       row_number % 13 AS category,
       (2000 + row_number % 28)::text AS period,
       row_number % 997 AS quantity,
       row_number % 101 AS total,
       row_number % 2 = 0 AS active,
       row_number % 17 AS warehouse,
       row_number % 23 AS team,
       row_number % 29 AS status,
       row_number % 39 AS batch
FROM generate_series(1, 100000) AS sequence(row_number);
