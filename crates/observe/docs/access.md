# Who may open the dashboard

[Back to the guide](README.md)

In the `local` environment the dashboard is open until you set a rule of your own, so you can start using it without setting anything up. Everywhere else it is closed until you say who may open it. There are two ways, and you can use both.

## With a token

Set a secret of at least 16 characters:

```ini
OBSERVE_TOKEN=a-long-random-secret-only-your-team-knows
```

Anyone who opens the dashboard is asked for it:

![The sign-in page](images/signin.png)

Signing in is remembered in that browser for thirty days. **Sign out** is at the bottom of the navigation, and changing the token signs everyone out. The form takes ten tries a minute, compares the token in a way that doesn't give away how much of it was right, and refuses posts from other sites.

## With a rule of your own

To let in the users your application already knows, give a rule that looks at the request:

```rust
config.section_mut::<ObserveConfig>().allow(|request| async move {
    Ok(request.user::<User>().await?.is_some_and(|user| user.is_admin))
});
```

The rule runs for every page and every call the dashboard makes. Someone it doesn't let in, and who has no token, sees this page:

![The closed page](images/closed.png)

A rule is asked in every environment, `local` too: once you set one, the dashboard on your own machine is closed to everyone it turns away. To keep it open there while you develop, set the rule only outside `local`:

```rust
if !config.app.env.is_local() {
    config.section_mut::<ObserveConfig>().allow(|request| async move {
        Ok(request.user::<User>().await?.is_some_and(|user| user.is_admin))
    });
}
```

## What the dashboard sends with every page

The dashboard's pages tell the browser to load scripts, styles and fonts only from your application, never to show the dashboard inside a frame on another site, and not to send its address to other sites. Changing an error's state needs the session's CSRF token, like any other form of your application.

The [README](../README.md#who-may-open-the-dashboard) has the details of both settings.
