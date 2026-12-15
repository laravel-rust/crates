# Slow functions and blocked threads

[Back to the guide](README.md)

![Slow functions](images/slow-functions.png)

The **Slow functions** page is about your own code: the functions that are slow, the ones that hold a thread up, and the handlers whose own code takes the time.

Both lists of the page are searched by one bar: `why: blocking`, `module: app::jobs*`, `location: src/handlers.rs* and p95 > 100ms`. See [Searching](search.md).

## Your functions

A function here is a span you open yourself:

```rust
#[tracing::instrument(skip_all, fields(order = order_id))]
async fn reserve_stock(order_id: i64) -> laravel::Result<()> {
    // ...
    Ok(())
}
```

or a piece of work you name with `measure` (for a future) or `measure_sync` (for a closure):

```rust
let lines = laravel_observe::measure("load_invoice_lines", load_lines(order)).await?;
let pdf = laravel_observe::measure_sync("render_invoice_pdf", || render(&lines));
```

Functions are told apart by module and name, and each row shows where in your code its span is opened. A function is **slow** when 95 out of 100 of its calls took longer than `OBSERVE_SLOW_FUNCTION_MS`, 100 ms unless you set it.

The columns say how many times it ran, its 95th percentile and median, its total time and how much of it is its own code, how long a call keeps a thread, how many times it **blocked**, and which route or job calls it most.

## Blocked threads

Laravel Rust runs on an async runtime: a few threads take turns running many requests and jobs, and a task gives its thread back each time it waits for the database, the network or a timer. A task that computes for long, or calls something that blocks, such as `std::thread::sleep`, a synchronous file read, a large JSON document or a heavy hash, keeps its thread from every other task until it is done. Requests that have nothing to do with it wait.

Observe times every stretch your code keeps a thread. A stretch of `OBSERVE_BLOCKING_MS` or longer, 50 ms unless you set it, holds the thread up. A function that does so at least twice, and in at least one call in two hundred, is listed as **blocking**. In the picture, `render_invoice_pdf` takes 90 ms of a thread every time it runs.

Fix it by moving the work off the runtime's threads:

```rust
let pdf = laravel::task::spawn_blocking(move || render(&lines)).await?;
```

or by breaking it into smaller parts that give the thread back in between.

Two limits to keep in mind. The stretches are measured by the clock: on a machine that is short of processor time, a stretch includes the time the system gave the thread to other work, which is why one long stretch does not make a function blocking. And a debug build is many times slower than a release build, so judge blocking in a release build.

Statements, outgoing requests and the rest of Laravel's own work are not judged: the drivers do it on threads of their own.

## Handlers whose own code stands out

The second table lists routes, jobs and commands by their **own time**: how long they took, less the statements, outgoing requests, cache, mail and functions inside them. What is left is code you haven't wrapped in a span: rendering, computing, waiting on a lock or a channel.

A handler is listed when its own time is `OBSERVE_SLOW_FUNCTION_MS` or more on average, or when its own code blocks a thread. A function under it that blocks is that function's finding, not the handler's, so the handler isn't listed for it.

To see what a slow handler does with its time, name the parts you suspect with `measure` or `#[tracing::instrument]`. They then show in its waterfall, and on this page.

The page of one function, or of one handler, shows its own code per call, its time on a thread, and how many times its own code held a thread too long.
