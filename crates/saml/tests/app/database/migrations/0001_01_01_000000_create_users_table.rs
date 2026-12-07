use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email");
            table.string("saml_idp");
            table.string("saml_id");
            table.string("password").nullable();
            table.remember_token();
            table.timestamps();
            table.unique(["saml_idp", "saml_id"]);
        })
        .await
}
