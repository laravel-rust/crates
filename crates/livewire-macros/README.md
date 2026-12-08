# laravel-livewire-macros

[![Crates.io](https://img.shields.io/crates/v/laravel-livewire-macros.svg)](https://crates.io/crates/laravel-livewire-macros)
[![Documentation](https://docs.rs/laravel-livewire-macros/badge.svg)](https://docs.rs/laravel-livewire-macros)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

The procedural macros of [laravel-livewire](https://crates.io/crates/laravel-livewire), Livewire for Laravel Rust: `#[derive(Component)]`, which reads a component's fields, `#[component]`, which reads its methods, and `#[derive(Wireable)]`, for a struct or an enum of your own in a component's state.

Don't depend on this crate yourself. `laravel-livewire` re-exports the macros, and the code they write calls into it:

```rust,ignore
use laravel_livewire::prelude::*;

#[derive(Default, Component)]
pub struct Counter {
    pub count: i64,
}

#[component]
impl Counter {
    #[action]
    fn increment(&mut self) {
        self.count += 1;
    }
}
```

The [laravel-livewire README](https://github.com/laravel-rust/crates/tree/main/crates/livewire) explains components, their attributes and their lifecycle hooks.

## License

MIT. See [LICENSE.md](LICENSE.md).
