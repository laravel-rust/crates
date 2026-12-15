# Finding your way around

[Back to the guide](README.md)

## The overview

![The overview](images/overview.png)

The overview is the first page and the one to come back to. From the top:

- **One sentence** about the window you are looking at: how many requests, how many failed, how fast they were.
- **The headline figures**: requests, server errors, median and 95th percentile response time, job runs and open errors. Once there is a window before this one to compare with, each says how it changed, so a 95th percentile of 180 ms that was 90 ms an hour ago stands out at once.
- **Requests and response time** over the window, as charts.
- **The slowest and the busiest routes.** Slowest by 95th percentile, busiest by calls. Each row opens the route's page.
- **Where request time goes**: how the time of all requests splits between database statements, outgoing requests, cache, mail, your own spans and the handlers' own code.
- **What stands out**: how many statements are slow, heavy or run once per row, how many functions and handlers are slow or block the runtime, and how many processes keep taking more memory. Each line leads to the [Slow queries](slow-queries.md), the [Slow functions](slow-functions.md) or the [Instances](services.md#the-instances-page) page.
- **Open errors**, the most recent first.

## The window, the tape and Live

Every page reads the same window of time. Choose its length at the top right: 15 minutes, an hour, 6 or 24 hours, 7 or 30 days.

Above every page runs **the tape**: the last day, week or month at a glance, with the window you are looking at marked on it. Drag across the tape to look at any other stretch of time. The address follows the window, so a link you share opens the same stretch.

A window that ends at now follows new activity every few seconds. Press **Live** to pause it while you read, and again to follow on.

## Searching

Every list has a search bar that reads the Kibana Query Language: `status >= 500 and duration > 1s` on the Traces page, `level >= warn and fields.order: 349` on the Logs page, `p95 > 200ms` on any list of operations. The bar suggests fields and values as you type, and the values in a list add themselves to the search at a click. [Searching](search.md) is the page about it.

## The navigation

The sections down the left are grouped by what they are for:

- **Overview** and **Instances**, the processes the application runs in, with a count beside it when the memory of one keeps growing. A dashboard that shows several services has **Services** between them, and a list above the navigation to choose the service in view. [Several services, one dashboard](services.md) is the page about those.
- **Activity**: Requests, Jobs, Commands and Scheduled tasks. Ticks, Background tasks and Workflows appear once your application runs one.
- **Where time goes**: Queries, Outgoing requests, Cache, Redis, Mail, Views and Your spans. Each appears once your application uses it.
- **Findings**: Slow queries and Slow functions, each with the number of things it flags in the window.
- **Investigate**: Errors, Traces and Logs.

At the bottom: the application's name, its environment and release, the switch between the light and the dark theme, and **Sign out** when you signed in with a token. A dashboard that shows another service names that service there, and the application that shows it.

![The overview in the dark theme](images/overview-dark.png)

The dashboard starts in the theme your system uses and follows it when it changes, until you choose one yourself.

## Tables, keyboards, phones and paper

Every chart can be shown as a table: use the table button in its corner. Every row that leads somewhere is a link, so it opens in a new tab as you'd expect, and the keyboard reaches what the mouse does. The one shortcut made for a pointer is the pair of buttons beside a value in a list; what they do is write a test into the search bar, which the keyboard does by typing it.

On a phone the sections become one row that scrolls sideways, and lists and waterfalls stack so that nothing needs zooming.

![The overview on a phone](images/phone-overview.png) ![One execution on a phone](images/phone-trace.png)

A page also prints: on white paper, without the navigation, with a line that says which application and which window the sheet shows.
