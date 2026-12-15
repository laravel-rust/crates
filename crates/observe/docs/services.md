# Several services, one dashboard

[Back to the guide](README.md)

One application records what it does and shows it at `/observe`. A system of many services is watched from one place: every process of every service records into one database, and one application serves the dashboard for all of them. [The README](../README.md#several-services-one-dashboard) says how to set that up, with `OBSERVE_MODE` and `OBSERVE_DATABASE_URL`. This page walks through what you see once it is.

The pictures come from a small system: a storefront that asks an orders service and a billing service on every checkout, an orders service of two pods that asks inventory, and a queue worker that tells the orders service to ship.

## Choosing a service

![The overview of one service, with the list of services above the navigation](images/service-overview.png)

A dashboard that shows more than one service shows one at a time. The list at the head of the navigation chooses which, and every page, the tape and the search then show that service: its requests, its jobs, its queries, its errors, its logs.

The address names the service, so a link you share opens the same service. Choosing another service keeps you in the section you are in. From the page of one execution or one route it leads to that section's list, because what was open belongs to the service you left.

At the foot of the navigation is the service in view and the application that shows it.

## The Services page

![The services of a system](images/services.png)

**Services** lists every service the dashboard shows, in the window you are looking at:

- **Processes**: how many of its processes are up, of those that ran in the window. All up is green, some is yellow, none is red.
- **Requests**, **server errors**, the **average** and the **95th percentile** of its response time.
- **Job runs**, with how many failed.
- **Open errors**, as a link to them.
- **Last heard**: when one of its processes last said that it is alive.

A service's name opens its overview.

### Who calls whom

Under the list is a map of the services: a line from each service to every service it calls, wider the more calls it carried, with their number where it arrives. A line is red when some of those calls failed, and dashed when it stands for jobs one service dispatched and another ran. A box opens that service.

The table below the map says the same in figures: from, to, how many calls were seen, how many failed, and how long they took on average.

The calls are counted among the executions that were kept one by one: a call shows once the request that made it and the request that answered it were both kept. With `OBSERVE_SAMPLE_RATE` below `1`, more calls were made than are counted.

## The Instances page

![The processes of a service](images/instances.png)

**Instances** lists the processes of the service in view that stay: its servers, its queue workers, and commands that keep running because Laravel gives them ticks. A console command is not listed, and neither is a run of the scheduler: it runs and ends, and is neither up nor silent. Where it ran is on its own page, and `role: command` finds the commands on the Traces page.

Under their cluster and namespace, each process shows:

- **Its name**: the pod it runs in, or its host name and process identifier outside one. Its role, its container and its node stand beside it. The name opens the Traces page searched for what that process ran.
- **State**: up, and for how long, or silent, and when it was last heard from. A process says that it is alive every half minute, and counts as silent after a minute and a half.
- **Release**.
- **Requests**, **server errors** and the **average** response time of what this process answered, and its **job runs**.
- **Processor**: the processors it kept busy on average, as a share of its limit, or of the machine's processors when it has no limit.
- **Memory**: what it holds of its own now, against its limit, with a small line of how that went over the window. Its own memory is its heap and its stacks. The files it has mapped are left out, because the system takes those back when memory is short; point at the figure for what it holds with them, which is what `ps` and `top` show.
- **Memory growth**, when its memory keeps growing.

The chart above the list draws the memory of each process through the window: a reading a minute in the window of an hour, and further apart in a longer one. With more than eight processes it draws the eight that held the most.

Processor time and memory are read on Linux, and the limits are those of the control groups a process is in: its container's, or the ones systemd gives a service. Elsewhere the processes are listed without them.

### Memory that keeps growing

![A process whose memory keeps growing](images/instances-growing.png)

A process whose memory only grows is pointed out in a panel of its own:

> billing-5b8d6-m3n7v has gained 164.4 MB in 1 hour, 164.4 MB an hour, and has not given any of it back. At this rate it reaches its limit of 6 GB in about 35 hours.

The last sentence is there when the process has a limit. The same process is counted on the overview, under **What stands out**, and beside the Instances link in the navigation.

A process is pointed out when the memory it holds of its own climbs along a line up to its latest reading, gains at least a tenth and at least 8 MB, and never comes back down by more than a twentieth. A process that has stopped is still pointed out in a window that holds its climb, as one that kept growing: the pod that was killed for running out of memory is the one you are looking for. That takes thirty readings: half an hour in the window of an hour, where there is a reading a minute, and two and a half hours in the window of six, where they are five minutes apart. The last hour shows it soonest, and the 15 minute window never does. What a process takes when it starts is not counted, and memory that climbs and is given back is not pointed out: that is use, not loss.

It tells you that memory is being kept, not where. The usual places are a cache or a map with no limit, a list that is added to and never cleared, and tasks that are started and never end.

## One trace across services

A request one service makes to another takes its trace along, and the other service continues it. The page of an execution then shows more than its own service.

![A trace that passes through four services](images/trace-flow.png)

**On the same trace** draws the whole trace: every execution that was kept of it, from the first request to the last job, in the order they started. There is a lifeline for whoever started the trace and one for each service it passed through. A request is a whole line from the service that made it to the service that answered, with what was asked for above the line, and the status and the time it took below. Work that waited in a queue is a dashed line. The execution the page is about is marked, and every other line leads to that execution's page, in its own service.

The table under the drawing lists the same executions, each with its service.

The three views of the execution itself know about the other services too:

- In the **waterfall**, a request another service answered carries that service's name, and its details lead to what the service did.
- In the **graph**, what the other service did stands beside the request that asked for it.
- In the **sequence**, the request goes to a lifeline named after the service, not after the host it was sent to.

![The sequence of a request that asks two other services](images/trace-services-sequence.png)

To list everything on a trace in one service, search its Traces page for `trace:` and the identifier. To find what ran in one place, search for where: `namespace: shop`, `pod: orders-7c9b4-*`, `cluster: eu-1 and not role: worker`. The page of an execution says where it ran, and each part of that is a link to the executions that ran there.

Each service reads its own clock, so two executions that started a few milliseconds apart on two machines may be drawn out of order.

## When there is nothing yet

A dashboard that only serves has nothing of its own to show. Until a service has recorded into its database it says so, and looks again every few seconds: the first service appears by itself.
