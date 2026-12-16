//! What may travel in a component's state: [`Wireable`].
//!
//! What the trait keeps out, as tests. A model inside an enum:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::Wireable;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Clone, Default, Serialize, Deserialize, Wireable)]
//! pub enum Slot {
//!     #[default]
//!     Empty,
//!     One(Note),
//! }
//! ```
//!
//! A struct that holds a model and doesn't derive `Wireable`, as a property:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Clone, Default, Serialize, Deserialize)]
//! pub struct NoteForm {
//!     pub note: Option<Note>,
//! }
//!
//! #[derive(Default, Component)]
//! pub struct Editor {
//!     pub form: NoteForm,
//! }
//!
//! #[component]
//! impl Editor {}
//! ```
//!
//! A model in a standard type other than `Option<T>` and `Vec<T>`, as a property:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Board {
//!     pub pinned: Option<Vec<Note>>,
//! }
//!
//! #[component]
//! impl Board {}
//! ```
//!
//! The same as an argument that the browser sends:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Clone, Default, Serialize, Deserialize)]
//! pub struct NoteForm {
//!     pub note: Option<Note>,
//! }
//!
//! #[derive(Default, Component)]
//! pub struct Editor {}
//!
//! #[component]
//! impl Editor {
//!     #[action]
//!     fn save(&mut self, form: NoteForm) {
//!         let _ = form;
//!     }
//! }
//! ```
//!
//! And as a parameter of `mount`, which a template may fill from what the page changed:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Clone, Default, Serialize, Deserialize)]
//! pub struct NoteForm {
//!     pub note: Option<Note>,
//! }
//!
//! #[derive(Default, Component)]
//! pub struct Editor {}
//!
//! #[component]
//! impl Editor {
//!     fn mount(&mut self, form: NoteForm) {
//!         let _ = form;
//!     }
//! }
//! ```
//!
//! `Wireable` derived for a model:
//!
//! ```compile_fail,E0308
//! # use laravel::model::model;
//! use laravel_livewire::Wireable;
//!
//! #[model]
//! #[derive(serde::Deserialize, Wireable)]
//! pub struct Note {
//!     pub id: i64,
//!     pub title: String,
//! }
//! ```
//!
//! `Wireable` implemented by hand:
//!
//! ```compile_fail,E0277
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! impl laravel_livewire::Wireable for Note {}
//! ```
//!
//! And `#[wireable(unchecked)]` for a type that names a model, on a field:
//!
//! ```compile_fail,E0308
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::Wireable;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Clone, Default, Serialize, Deserialize, Wireable)]
//! pub struct NoteForm {
//!     #[wireable(unchecked)]
//!     pub note: Option<Note>,
//! }
//! ```
//!
//! or on a property:
//!
//! ```compile_fail,E0308
//! # use laravel::model::model;
//! # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Board {
//!     #[wireable(unchecked)]
//!     pub pinned: Option<Vec<Note>>,
//! }
//!
//! #[component]
//! impl Board {}
//! ```

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::marker::PhantomData;

use crate::kind::WireModel;
use crate::model_key::ModelKey;

/// A type that may travel to the browser and back as it is: as a public property that isn't a
/// model, inside one, or as an argument of `mount`, an action or a listener.
///
/// Numbers, `bool`, `char`, `String`, `Option`, `Vec`, arrays, tuples, maps, sets,
/// `serde_json::Value`, Laravel Rust's dates, times, `Decimal`, `Uuid` and `Ulid`, and
/// [`ModelKey`] are `Wireable`. Derive it for your own structs and enums, next to serde's traits:
///
/// ```
/// use laravel_livewire::Wireable;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Default, Serialize, Deserialize, Wireable)]
/// pub struct Address {
///     pub street: String,
///     pub city: String,
/// }
///
/// #[derive(Clone, Copy, Default, Serialize, Deserialize, Wireable)]
/// pub enum Plan {
///     #[default]
///     Free,
///     Team,
/// }
/// ```
///
/// The derive needs every field to be `Wireable`, as serde's derives need every field to be
/// `Serialize`. A model never is: it would travel with every field it serializes, and the
/// browser could send back another record's key, or a record that doesn't exist. So a model is a
/// property of its own, as `T`, `Option<T>` or `Vec<T>`, which travel as route keys, and inside
/// another type it is a [`ModelKey`]. Anything else fails to compile, also behind a type alias:
///
/// ```compile_fail,E0277
/// # use laravel::model::model;
/// # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
/// use laravel_livewire::Wireable;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Default, Serialize, Deserialize, Wireable)]
/// pub struct NoteForm {
///     pub note: Option<Note>, // a `ModelKey<Note>` would do
///     pub comment: String,
/// }
/// ```
///
/// ```compile_fail,E0277
/// # use laravel::model::model;
/// # #[model] #[derive(serde::Deserialize)] pub struct Note { pub id: i64, pub title: String }
/// use laravel_livewire::prelude::*;
///
/// pub type Pinned = Option<Vec<Note>>;
///
/// #[derive(Default, Component)]
/// pub struct Board {
///     pub pinned: Pinned,
/// }
///
/// #[component]
/// impl Board {}
/// ```
///
/// The trait is implemented by its derive, which refuses a model, and isn't meant to be
/// implemented by hand: an `impl Wireable` of your own doesn't compile without also naming a
/// hidden trait, and a type that does so has none of the derive's checks. For a field whose
/// type comes from another crate and holds no model, such as a currency type, say so with
/// `#[wireable(unchecked)]`, on a field of a type that derives `Wireable` or on a component's
/// property. The field's type is then taken as it is, unless it names a model, as
/// `Option<Note>` does. That check reads the type as it is written and nothing behind it: a
/// model inside a type alias, or inside a type of your own marked this way, isn't seen, and it
/// would travel with every field it serializes. So mark only types that hold no model:
///
/// ```
/// # mod money { #[derive(Clone, Default, serde::Serialize, serde::Deserialize)] pub struct Money(pub i64); }
/// use laravel_livewire::Wireable;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Default, Serialize, Deserialize, Wireable)]
/// pub struct Line {
///     pub product: String,
///     #[wireable(unchecked)]
///     pub price: money::Money,
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't travel in a component's state",
    label = "`{Self}` isn't `Wireable`",
    note = "derive `Wireable` for a struct or an enum of your own: `#[derive(Serialize, Deserialize, Wireable)]`",
    note = "a model is a property of its own, as `T`, `Option<T>` or `Vec<T>`; inside another type, keep it as a `ModelKey<T>`"
)]
pub trait Wireable: Sealed {}

/// What keeps [`Wireable`] to its derive, which refuses models.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`Wireable` can't be implemented by hand",
    label = "derive it instead: `#[derive(Wireable)]`",
    note = "for a field whose type comes from another crate and holds no model, use `#[wireable(unchecked)]`"
)]
pub trait Sealed {}

/// Fails to compile unless `T` is [`Wireable`]: what `#[derive(Wireable)]` checks every field
/// with.
#[doc(hidden)]
pub const fn wireable<T: ?Sized + Wireable>() {}

macro_rules! wireable {
    ($($ty:ty),* $(,)?) => {
        $(
            impl Sealed for $ty {}
            impl Wireable for $ty {}
        )*
    };
}

macro_rules! wireable_with {
    ($([$($generics:tt)*] $ty:ty),* $(,)?) => {
        $(
            impl<$($generics)*> Sealed for $ty {}
            impl<$($generics)*> Wireable for $ty {}
        )*
    };
}

macro_rules! wireable_tuples {
    ($(($($item:ident),+)),* $(,)?) => {
        $(
            impl<$($item: Wireable),+> Sealed for ($($item,)+) {}
            impl<$($item: Wireable),+> Wireable for ($($item,)+) {}
        )*
    };
}

wireable!(
    (),
    bool,
    char,
    str,
    String,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    f32,
    f64,
    std::num::NonZeroI8,
    std::num::NonZeroI16,
    std::num::NonZeroI32,
    std::num::NonZeroI64,
    std::num::NonZeroI128,
    std::num::NonZeroIsize,
    std::num::NonZeroU8,
    std::num::NonZeroU16,
    std::num::NonZeroU32,
    std::num::NonZeroU64,
    std::num::NonZeroU128,
    std::num::NonZeroUsize,
    std::time::Duration,
    std::path::PathBuf,
    std::net::IpAddr,
    std::net::Ipv4Addr,
    std::net::Ipv6Addr,
    std::net::SocketAddr,
    crate::pagination::Paginators,
    serde_json::Value,
    serde_json::Number,
    serde_json::Map<String, serde_json::Value>,
    laravel::numeric::Decimal,
    laravel::str::Ulid,
    laravel::str::Uuid,
    laravel::time::ExactDuration,
    laravel::time::SignedDuration,
    laravel::time::Span,
    laravel::time::Timestamp,
    laravel::time::Weekday,
    laravel::time::ZonedDateTime,
    laravel::time::civil::Date,
    laravel::time::civil::DateTime,
    laravel::time::civil::Time,
);

wireable_with!(
    [T: Wireable] Option<T>,
    [T: Wireable] Vec<T>,
    [T: Wireable] VecDeque<T>,
    [T: Wireable] [T],
    [T: Wireable, const N: usize] [T; N],
    [T: ?Sized + Wireable] Box<T>,
    [T: ?Sized + ToOwned + Wireable] Cow<'_, T>,
    [T: ?Sized] PhantomData<T>,
    [T: Wireable, E: Wireable] Result<T, E>,
    [K: Wireable, V: Wireable, S] HashMap<K, V, S>,
    [K: Wireable, V: Wireable] BTreeMap<K, V>,
    [T: Wireable, S] HashSet<T, S>,
    [T: Wireable] BTreeSet<T>,
    [K: Wireable, V: Wireable, S] indexmap::IndexMap<K, V, S>,
    [T: Wireable, S] indexmap::IndexSet<T, S>,
    // The model stays on the server: only its key travels.
    [T: WireModel] ModelKey<T>,
);

wireable_tuples!(
    (A),
    (A, B),
    (A, B, C),
    (A, B, C, D),
    (A, B, C, D, E),
    (A, B, C, D, E, F),
    (A, B, C, D, E, F, G),
    (A, B, C, D, E, F, G, H),
    (A, B, C, D, E, F, G, H, I),
    (A, B, C, D, E, F, G, H, I, J),
    (A, B, C, D, E, F, G, H, I, J, K),
    (A, B, C, D, E, F, G, H, I, J, K, L),
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_serde_and_laravel_offer_travels() {
        wireable::<(bool, char, i64, u8, f64, String, ())>();
        wireable::<Option<Vec<Option<String>>>>();
        wireable::<[u8; 4]>();
        wireable::<Box<str>>();
        wireable::<Cow<'static, str>>();
        wireable::<HashMap<String, Vec<i64>>>();
        wireable::<BTreeMap<String, BTreeSet<u32>>>();
        wireable::<indexmap::IndexMap<String, serde_json::Value>>();
        wireable::<serde_json::Map<String, serde_json::Value>>();
        wireable::<laravel::time::Timestamp>();
        wireable::<laravel::time::civil::Date>();
        wireable::<laravel::numeric::Decimal>();
        wireable::<laravel::str::Uuid>();
        wireable::<Result<Vec<u8>, String>>();
        wireable::<PhantomData<fn()>>();
        wireable::<ModelKey<Account>>();
    }

    /// A model of the test's own, which only its key lets travel.
    #[derive(Debug, Clone, serde::Serialize)]
    struct Account {
        id: i64,
    }

    impl laravel::routing::RouteModel for Account {
        const PARAMETER: &'static str = "account";

        type Key = i64;

        async fn find(key: i64) -> laravel::Result<Option<Self>> {
            Ok(Some(Self { id: key }))
        }
    }

    impl laravel::url::RouteParam for Account {
        fn to_route_param(&self) -> String {
            self.id.to_string()
        }
    }

    /// Laravel Rust writes a ULID in lowercase and reads either case, so a page that holds one
    /// in uppercase, from before Laravel Rust 0.4, is still read.
    #[test]
    fn a_ulid_is_read_in_either_case_and_written_in_lowercase() {
        let upper = serde_json::json!("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let ulid: laravel::str::Ulid = serde_json::from_value(upper).unwrap();
        assert_eq!(
            serde_json::to_value(ulid).unwrap(),
            serde_json::json!("01arz3ndektsv4rrffq69g5fav")
        );
    }

    #[test]
    fn a_model_key_travels_as_a_marker_with_the_key() {
        let key = ModelKey::new(&Account { id: 7 });
        assert_eq!(
            serde_json::to_value(&key).unwrap(),
            serde_json::json!({ crate::value::MODEL_MARKER: "account", "key": "7" })
        );
    }
}
