# The laravel-observe guide

[laravel-observe](https://crates.io/crates/laravel-observe) records what your Laravel Rust application does and serves a dashboard for it at `/observe`. This guide walks through every screen of that dashboard, with pictures, and says what each one is for.

To install and configure the package, start with [its README](../README.md). Everything below assumes the provider is registered and the migrations have run.

![The overview](images/overview.png)

## Contents

1. [Finding your way around](tour.md): the overview, the tape, the time window, the navigation, themes and phones
2. [Requests, jobs, commands and scheduled tasks](activity.md): the lists, and the page of one route, job or command
3. [Where the time goes](time-spent.md): queries, outgoing requests, cache, mail, views and your own spans
4. [Slow queries and the indexes they need](slow-queries.md)
5. [Slow functions and blocked threads](slow-functions.md)
6. [Errors](errors.md)
7. [Traces](traces.md): one execution as a waterfall, a graph or a sequence, and the jobs it dispatched
8. [Logs](logs.md)
9. [Searching](search.md): the search bar of every list, the Kibana Query Language, and what each list is searched by
10. [Several services, one dashboard](services.md): choosing a service, the Services page and its map, the processes of a service, memory that keeps growing, and one trace across services
11. [Who may open the dashboard](access.md): the sign-in page and the closed page
12. [When something looks wrong](troubleshooting.md)

## Every screen at a glance

| Screen | Address | Guide |
| --- | --- | --- |
| Overview | `/observe` | [Finding your way around](tour.md) |
| Services | `/observe/services` | [Several services](services.md#the-services-page) |
| Instances | `/observe/instances` | [Several services](services.md#the-instances-page) |
| Requests, Jobs, Commands, Scheduled tasks | `/observe/requests`, `/jobs`, `/commands`, `/schedule` | [Activity](activity.md) |
| One route, job, command or task | `/observe/requests/{id}` and so on | [Activity](activity.md#the-page-of-one-route) |
| Queries, Outgoing requests, Cache, Redis, Mail, Views, Your spans | `/observe/queries`, `/outgoing`, `/cache`, `/redis`, `/mail`, `/views`, `/spans` | [Where the time goes](time-spent.md) |
| One statement | `/observe/queries/{id}` | [Where the time goes](time-spent.md#the-page-of-one-statement) |
| Slow queries | `/observe/slow-queries` | [Slow queries](slow-queries.md) |
| Slow functions | `/observe/functions` | [Slow functions](slow-functions.md) |
| Errors, and one error | `/observe/errors`, `/observe/errors/{id}` | [Errors](errors.md) |
| Traces, and one execution | `/observe/traces`, `/observe/traces/{id}` | [Traces](traces.md) |
| Logs | `/observe/logs` | [Logs](logs.md) |
| The search bar of every list | `?q=` on each of them | [Searching](search.md) |
| Sign-in and closed pages | `/observe/login` | [Access](access.md) |

The pictures in this guide come from a small shop built on Laravel Rust, with traffic sent to it for twenty minutes: product pages, a search, a cart, a checkout that sends an email from a job, a report on a table without the index it needs, and an invoice that renders a PDF on the request's thread. The pictures of several services come from four copies of it that call each other.

## Author

Observe and this guide are written by [Muhammad Usama Riaz](https://www.linkedin.com/in/muhammad-usama-riaz-b0a778b1/).
