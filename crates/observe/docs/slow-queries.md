# Slow queries and the indexes they need

[Back to the guide](README.md)

![Slow queries](images/slow-queries.png)

The **Slow queries** page lists the statements worth a look in the window, says why, and for each one says whether an index serves it.

## What makes a statement stand out

- **Slow**: 95 out of 100 of its runs took longer than `OBSERVE_SLOW_QUERY_MS`, 100 ms unless you set it.
- **Heavy**: it takes a fifth or more of all the time your application spends in the database, over ten runs or more. A statement can be quick and still heavy, because it runs all the time.
- **Repeated**: one request or job ran it five times or more. That is usually a statement run once for every row of a list, the N+1 problem.

The sentence at the top counts them, and the navigation shows the same count beside **Slow queries**, so you see it from every page.

Search the list by why a statement stands out, by a table, or by its figures: `why: repeated`, `table: orders`, `share > 20 or calls > 1000`. The sentence at the top keeps counting everything that stands out in the window, and says how many of them the search finds. [Searching](search.md) has the language and the fields.

## The indexes that would help

The panel at the top gathers the indexes worth adding, the one that would serve the most time first. For each it says:

- the table and the columns, in the order the index needs them;
- why: which columns the statements filter on, and which they sort or group by;
- how many statements it would serve and how long they took together in the window;
- the index as SQL, and as a line for a migration, each with a copy button.

```rust
tx.schema().alter("visits", |table| { table.index(["customer", "visited_at"]); }).await?;
```

Paste the line into a new migration and run it. Within a minute, the page reads the table's indexes again and says the statement is served.

When a suggestion starts with the columns of an index the table already has, the page says so: the new index can take the old one's place, and you can drop the old one once nothing else needs it. When a longer suggestion covers a shorter one on the same table, only the longer one is listed, because one index serves both.

## The statements

Below the indexes, the flagged statements, by the time they took. For each: its text, why it stands out, calls, 95th percentile, total time and share of all database time, where it runs most, and a short verdict on its indexes:

- **Uses** and the name of the index that serves it.
- **Add** and the columns of the index to add. It is in the panel above.
- A dash when no index applies. The statement's own page says why: it reads the whole table, it filters only in ways an index can't use (a pattern match, a not-equal, a function around the column), it names columns the table doesn't have, or it filters in a way Observe could not follow.

A repeated statement shows how many times it ran in each execution. The fix for that is rarely an index: load the rows in one statement, with `where id in (...)` or a join, instead of one statement per row.

Open a statement for its own page: its text, the same advice, and where it runs.

![The page of one statement](images/statement.png)

## How the advice is made, and how far to trust it

When you open the page, Observe reads each flagged statement's text for the tables and the columns it filters, joins, sorts and groups on. It asks your database which indexes those tables have, and checks whether one of them starts with the right columns. If none does, it puts together the one that would: the columns compared with `=` first, then one column compared by range or used for sorting. What the database said about a table is kept for a minute.

Treat a suggestion as a lead, not a verdict:

- Observe doesn't know how many rows a table has, how many distinct values a column holds, or how your database will plan the statement. An index on a column with two values, such as a flag, rarely helps.
- A statement with `or`, a subquery, a union or a window function is followed only in part. A suggestion for it says to check it against the query plan before you add it.
- Statement text is stored with its values replaced by `?`, and a very long statement is cut before it is stored. Advice on a cut statement says the same.

Before you add an index to a large table in production, run the statement with `EXPLAIN` to see what the database will do, and add the index in a way that doesn't hold the table for long: `create index concurrently` on PostgreSQL, or an online schema change on MySQL.
