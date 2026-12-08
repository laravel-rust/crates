//! The components an application has, found by name.

use std::any::TypeId;
use std::collections::HashMap;
use std::sync::OnceLock;

use laravel::validation::ValidationError;
use serde_json::{Map, Value};

use crate::BoxFuture;
use crate::component::{
    Args, Component, ComponentInfo, Hook, HookOutcome, InputError, Properties, PropertyInfo,
};

/// A component, as `#[component]` registers it.
#[derive(Debug)]
pub struct Registration {
    type_id: fn() -> TypeId,
    type_name: fn() -> &'static str,
    name: fn() -> &'static str,
    create: fn() -> Box<dyn AnyComponent>,
    properties: fn() -> &'static [PropertyInfo],
    info: fn() -> &'static ComponentInfo,
    fields: fn() -> &'static [(&'static str, &'static str)],
    methods: fn() -> &'static [(&'static str, &'static str)],
}

inventory::collect!(Registration);

impl Registration {
    /// The registration of `C`.
    #[must_use]
    pub const fn of<C: Component>() -> Self {
        Self {
            type_id: TypeId::of::<C>,
            type_name: std::any::type_name::<C>,
            name: C::name,
            create: create::<C>,
            properties: C::properties,
            info: C::info,
            fields: C::__fields,
            methods: C::__methods,
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        (self.name)()
    }

    pub(crate) fn type_name(&self) -> &'static str {
        (self.type_name)()
    }

    pub(crate) fn create(&self) -> Box<dyn AnyComponent> {
        (self.create)()
    }

    pub(crate) fn properties(&self) -> &'static [PropertyInfo] {
        (self.properties)()
    }

    pub(crate) fn info(&self) -> &'static ComponentInfo {
        (self.info)()
    }

    /// The name in Rust of the field behind the property the browser knows as `name`, which
    /// is what `updating_<field>` and `updated_<field>` hooks are named after.
    pub(crate) fn field<'a>(&self, name: &'a str) -> &'a str {
        (self.fields)()
            .iter()
            .find(|(property, _)| *property == name)
            .map_or(name, |(_, field)| *field)
    }

    /// The properties' names, each with its field's name in Rust.
    pub(crate) fn fields(&self) -> &'static [(&'static str, &'static str)] {
        (self.fields)()
    }

    /// The name in Rust of the method the browser knows as `name`.
    pub(crate) fn method<'a>(&self, name: &'a str) -> &'a str {
        (self.methods)()
            .iter()
            .find(|(wire, _)| *wire == name)
            .map_or(name, |(_, method)| *method)
    }

    pub(crate) fn property(&self, name: &str) -> Option<&'static PropertyInfo> {
        self.properties()
            .iter()
            .find(|property| property.name == name)
    }
}

fn create<C: Component>() -> Box<dyn AnyComponent> {
    Box::new(C::default())
}

/// Every component in the binary, by name.
#[derive(Debug)]
pub(crate) struct Registry {
    by_name: HashMap<&'static str, &'static Registration>,
    by_type: HashMap<TypeId, &'static Registration>,
    problems: Vec<String>,
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();

impl Registry {
    pub(crate) fn get() -> &'static Self {
        REGISTRY.get_or_init(Self::build)
    }

    fn build() -> Self {
        let mut by_name: HashMap<&'static str, &'static Registration> = HashMap::new();
        let mut by_type = HashMap::new();
        let mut problems = Vec::new();
        for registration in inventory::iter::<Registration> {
            let name = registration.name();
            if let Some(existing) = by_name.get(name) {
                problems.push(format!(
                    "`{}` and `{}` are both named `{name}`: name one with `#[component(name = \"..\")]`",
                    existing.type_name(),
                    registration.type_name()
                ));
                continue;
            }
            for computed in registration.info().computed {
                if registration.property(computed).is_some() {
                    problems.push(format!(
                        "`{}` has a public property and a computed property both named `{computed}`",
                        registration.type_name()
                    ));
                }
            }
            by_name.insert(name, registration);
            by_type.insert((registration.type_id)(), registration);
        }
        Self {
            by_name,
            by_type,
            problems,
        }
    }

    /// The component named `name`.
    pub(crate) fn find(&self, name: &str) -> Option<&'static Registration> {
        self.by_name.get(name).copied()
    }

    /// The registration of `C`.
    pub(crate) fn of<C: Component>(&self) -> Option<&'static Registration> {
        self.by_type.get(&TypeId::of::<C>()).copied()
    }

    /// What is wrong with the components, such as two with the same name.
    pub(crate) fn problems(&self) -> &[String] {
        &self.problems
    }
}

/// The name of a component, from `#[component(name = "..")]` or from where it is: the module path
/// after a `livewire` module, in kebab case, without a last module named after the struct, then
/// the struct's own name. `app::livewire::posts::create_post::CreatePost` is
/// `posts.create-post`, as `App\Livewire\Posts\CreatePost` is in PHP.
#[must_use]
pub fn component_name(explicit: Option<&str>, module_path: &str, type_name: &str) -> String {
    if let Some(name) = explicit {
        return name.to_owned();
    }
    let segments: Vec<&str> = module_path.split("::").collect();
    let after = segments
        .iter()
        .position(|segment| *segment == "livewire")
        .map_or(&[][..], |index| &segments[index + 1..]);
    let own = kebab(type_name);
    let mut parts: Vec<String> = after.iter().map(|segment| kebab(segment)).collect();
    if parts.last() == Some(&own) {
        parts.pop();
    }
    parts.push(own);
    parts.join(".")
}

/// `CreatePost` and `create_post` become `create-post`.
pub(crate) fn kebab(name: &str) -> String {
    let name = name.strip_prefix("r#").unwrap_or(name);
    let mut kebab = String::with_capacity(name.len() + 4);
    for (index, character) in name.chars().enumerate() {
        if character == '_' {
            kebab.push('-');
        } else if character.is_uppercase() {
            if index > 0 && !kebab.ends_with('-') {
                kebab.push('-');
            }
            kebab.extend(character.to_lowercase());
        } else {
            kebab.push(character);
        }
    }
    kebab
}

/// A component whose type the caller doesn't know.
pub(crate) trait AnyComponent: Send + Sync {
    fn is_model_property(&self, name: &str) -> bool;
    fn dehydrate_properties(&self) -> laravel::Result<Map<String, Value>>;
    fn template_properties(&self) -> laravel::Result<Map<String, Value>>;
    fn hydrate_properties<'a>(
        &'a mut self,
        data: &'a Map<String, Value>,
    ) -> BoxFuture<'a, laravel::Result<()>>;
    fn get_property(&self, name: &str) -> Option<laravel::Result<Value>>;
    fn set_property<'a>(
        &'a mut self,
        name: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), InputError>>;
    fn validate_property(&self, name: &str) -> BoxFuture<'_, Result<(), ValidationError>>;
    fn url_bindings(&self) -> Vec<crate::component::UrlBinding>;
    fn hook<'a>(&'a mut self, hook: Hook<'a>) -> BoxFuture<'a, laravel::Result<HookOutcome>>;
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        args: Args<'a>,
    ) -> BoxFuture<'a, laravel::Result<Value>>;
    fn computed(&self) -> BoxFuture<'_, laravel::Result<Map<String, Value>>>;
    fn render(&mut self) -> BoxFuture<'_, laravel::Result<Option<laravel::view::View>>>;
}

impl<C: Component> AnyComponent for C {
    fn is_model_property(&self, name: &str) -> bool {
        Properties::is_model_property(self, name)
    }

    fn dehydrate_properties(&self) -> laravel::Result<Map<String, Value>> {
        Properties::dehydrate_properties(self)
    }

    fn template_properties(&self) -> laravel::Result<Map<String, Value>> {
        Properties::template_properties(self)
    }

    fn hydrate_properties<'a>(
        &'a mut self,
        data: &'a Map<String, Value>,
    ) -> BoxFuture<'a, laravel::Result<()>> {
        Properties::hydrate_properties(self, data)
    }

    fn get_property(&self, name: &str) -> Option<laravel::Result<Value>> {
        Properties::get_property(self, name)
    }

    fn set_property<'a>(
        &'a mut self,
        name: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), InputError>> {
        Properties::set_property(self, name, value)
    }

    fn validate_property(&self, name: &str) -> BoxFuture<'_, Result<(), ValidationError>> {
        Properties::validate_property(self, name)
    }
    fn url_bindings(&self) -> Vec<crate::component::UrlBinding> {
        Properties::url_bindings(self)
    }

    fn hook<'a>(&'a mut self, hook: Hook<'a>) -> BoxFuture<'a, laravel::Result<HookOutcome>> {
        Component::hook(self, hook)
    }

    fn call<'a>(
        &'a mut self,
        method: &'a str,
        args: Args<'a>,
    ) -> BoxFuture<'a, laravel::Result<Value>> {
        Component::call(self, method, args)
    }

    fn computed(&self) -> BoxFuture<'_, laravel::Result<Map<String, Value>>> {
        Component::computed(self)
    }

    fn render(&mut self) -> BoxFuture<'_, laravel::Result<Option<laravel::view::View>>> {
        Component::render(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_are_named_after_where_they_live() {
        assert_eq!(
            component_name(None, "app::livewire::counter", "Counter"),
            "counter"
        );
        assert_eq!(
            component_name(None, "app::livewire::posts::create_post", "CreatePost"),
            "posts.create-post"
        );
        assert_eq!(
            component_name(None, "app::livewire::posts", "CreatePost"),
            "posts.create-post"
        );
        assert_eq!(
            component_name(None, "app::livewire", "ShowPosts"),
            "show-posts"
        );
        assert_eq!(
            component_name(None, "package::components", "TodoList"),
            "todo-list"
        );
        assert_eq!(
            component_name(Some("admin.table"), "app::livewire::x", "X"),
            "admin.table"
        );
    }
}
