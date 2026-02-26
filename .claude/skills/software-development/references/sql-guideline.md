# SQL Guidelines

---

## 1. Never Use `SELECT *`

Always select only the columns you need. `SELECT *` fetches unnecessary data, prevents index-only scans, and breaks code silently when the schema changes.

```sql
-- Bad
SELECT * FROM users WHERE id = 1;

-- Good
SELECT id, name, email FROM users WHERE id = 1;
```

---

## 2. Use Optimistic Locking (CAS) for Concurrent Updates

Instead of pessimistic row-level locks, use a `version` column and a compare-and-swap update. Retry in the application layer on failure.

```sql
-- Read with version
SELECT id, balance, version FROM accounts WHERE id = 1;

-- Update only if version matches (CAS)
UPDATE accounts
SET balance = 90, version = version + 1
WHERE id = 1 AND version = 3;

-- If affected rows = 0, another process updated first → retry in application
```

- Add a `version INT NOT NULL DEFAULT 0` column to any table that needs concurrent write protection.
- Never use `SELECT ... FOR UPDATE` for high-throughput scenarios; it creates lock contention.

---

## 3. Avoid Large OFFSET in Pagination — Use Keyset / Deferred Join

`LIMIT n OFFSET m` forces the DB to scan and discard `m` rows. At large offsets this becomes very slow.

**Keyset pagination (preferred)** — use the last seen ID as a cursor:
```sql
-- First page
SELECT id, name FROM users ORDER BY id LIMIT 20;

-- Next page — pass the last id from previous result
SELECT id, name FROM users WHERE id > :last_id ORDER BY id LIMIT 20;
```

**Deferred join (when keyset is not possible)** — fetch only IDs first, then join back for full rows:
```sql
-- Bad (large offset)
SELECT id, name, email, bio FROM users ORDER BY id LIMIT 20 OFFSET 10000;

-- Good (deferred join)
SELECT u.id, u.name, u.email, u.bio
FROM users u
JOIN (
    SELECT id FROM users ORDER BY id LIMIT 20 OFFSET 10000
) sub ON u.id = sub.id;
```

---

## 4. Always Verify Index Coverage

Before shipping a query, run `EXPLAIN` (or `EXPLAIN ANALYZE`) and confirm the query uses an index, not a full table scan.

```sql
EXPLAIN SELECT id, name FROM users WHERE email = 'alice@example.com';
```

Checklist:
- Columns in `WHERE`, `JOIN ON`, and `ORDER BY` should be indexed.
- For composite indexes, order matters — put the most selective column first.
- Avoid functions on indexed columns in `WHERE` clauses; they disable index usage.

```sql
-- Bad — function call prevents index on created_at
WHERE DATE(created_at) = '2024-01-01'

-- Good — range scan uses index
WHERE created_at >= '2024-01-01' AND created_at < '2024-01-02'
```

---

## 5. Avoid `INSERT ... ON DUPLICATE KEY UPDATE` in MySQL

`ON DUPLICATE KEY UPDATE` has undefined behavior when multiple unique keys exist, silently updates the wrong row, and is non-portable. Instead, attempt the `INSERT`, catch the duplicate key error in the application layer, and handle it explicitly.

```go
// Application layer (Go example)
_, err := db.ExecContext(ctx, `INSERT INTO users (id, name) VALUES (?, ?)`, id, name)
if err != nil {
    var mysqlErr *mysql.MySQLError
    if errors.As(err, &mysqlErr) && mysqlErr.Number == 1062 {
        // Duplicate key — handle explicitly (update, skip, or return error)
        return ErrDuplicate
    }
    return err
}
```

---

## 6. Batch Updates via JOIN + Subquery (UNION ALL)

Avoid issuing N individual `UPDATE` statements in a loop. Use a single `UPDATE ... JOIN` with a derived table built from `UNION ALL`.

```sql
-- Bad: N round trips
UPDATE products SET price = 10.00 WHERE id = 1;
UPDATE products SET price = 20.00 WHERE id = 2;
UPDATE products SET price = 30.00 WHERE id = 3;

-- Good: single statement
UPDATE products p
JOIN (
    SELECT 1 AS id, 10.00 AS price
    UNION ALL
    SELECT 2,       20.00
    UNION ALL
    SELECT 3,       30.00
) AS vals ON p.id = vals.id
SET p.price = vals.price;
```

- Reduces round trips and allows the DB to optimize the batch as a single operation.
- In application code, build the `UNION ALL` block dynamically from a slice of values.
- For very large batches (> ~1000 rows), chunk into multiple statements to avoid excessive memory usage.
