use laravel::model::model;

#[model]
pub struct Contact {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub company: String,
}
