use oxide_auth::endpoint::Scope;
use product_os_store::{Expression, ProductOSRelationalObject, ProductOSRelationalStore};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};
use std::str::FromStr;
use std::sync::Arc;

#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCScopeStore {
    pub app_id: String,
    pub name: String,
    pub description: String,
}

impl Default for ProductOSOIDCScopeStore {
    fn default() -> Self {
        Self {
            app_id: "".to_string(),
            name: "".to_string(),
            description: "".to_string(),
        }
    }
}

#[allow(dead_code)]
impl ProductOSOIDCScopeStore {
    pub fn from(scope: &Scope, app_id: String) -> Self {
        Self {
            app_id,
            name: scope.to_string(),
            description: "".to_string(),
        }
    }

    pub fn to_scope(&self) -> Scope {
        Scope::from_str(self.name.as_str()).unwrap()
    }
}

#[derive(Clone)]
pub struct ProductOSOIDCScopes {
    store: Arc<ProductOSRelationalStore>,
}

#[allow(dead_code)]
impl ProductOSOIDCScopes {
    pub fn new(relational_store: Arc<ProductOSRelationalStore>) -> Self {
        Self {
            store: relational_store,
        }
    }

    pub async fn add_scope(
        &self,
        app_id: String,
        name: String,
        description: String,
    ) -> Result<(), ()> {
        match self
            .store
            .insert(
                &ProductOSOIDCScopeStore {
                    app_id,
                    name,
                    description,
                }
                .relational_insert(),
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(_) => Err(()),
        }
    }

    pub async fn remove_scope(&self, app_id: String, name: String) -> Result<(), ()> {
        match self
            .store
            .delete(&ProductOSOIDCScopeStore::relational_delete(
                Expression::And(
                    Box::new(Expression::EqualTo("app_id".to_string(), app_id)),
                    Box::new(Expression::EqualTo("name".to_string(), name)),
                ),
                None,
            ))
            .await
        {
            Ok(_) => Ok(()),
            Err(_) => Err(()),
        }
    }

    pub async fn get_scope(&self, app_id: String, name: String) -> Result<(String, String), ()> {
        match self
            .store
            .get_one::<ProductOSOIDCScopeStore>(&ProductOSOIDCScopeStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec![
                    "name".to_string(),
                    "description".to_string(),
                ]),
                Some(product_os_store::Expression::And(
                    Box::new(product_os_store::Expression::EqualTo(
                        "app_id".to_string(),
                        app_id.to_string(),
                    )),
                    Box::new(product_os_store::Expression::EqualTo(
                        "name".to_string(),
                        name.to_string(),
                    )),
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => Err(()),
                Some(scope) => Ok((scope.name, scope.description)),
            },
            Err(_e) => Err(()),
        }
    }

    pub async fn available_scopes(&self, app_id: String) -> Result<Vec<(Scope, String)>, ()> {
        let mut scopes = vec![];

        match self
            .store
            .get_all::<ProductOSOIDCScopeStore>(&ProductOSOIDCScopeStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec![
                    "name".to_string(),
                    "description".to_string(),
                ]),
                Some(product_os_store::Expression::EqualTo(
                    "app_id".to_string(),
                    app_id.to_string(),
                )),
            ))
            .await
        {
            Ok(res) => {
                for scope in res {
                    scopes.push((scope.to_scope(), scope.description.to_owned()));
                }

                Ok(scopes)
            }
            Err(_e) => Err(()),
        }
    }

    pub async fn test_valid_scope(
        &self,
        app_id: String,
        scopes_to_test: Scope,
        granted_scopes: Scope,
        separator: Option<&str>,
    ) -> Result<(), ()> {
        let sep = match separator {
            None => " ",
            Some(s) => s,
        };

        let scopes_to_test_vec = scopes_to_test
            .to_string()
            .split(sep)
            .collect::<Vec<&str>>()
            .iter()
            .map(|value| {
                return product_os_store::Value::String(value.to_string());
            })
            .collect::<Vec<product_os_store::Value>>();

        let granted_scopes_vec = granted_scopes
            .to_string()
            .split(sep)
            .collect::<Vec<&str>>()
            .iter()
            .map(|value| {
                return value.to_string();
            })
            .collect::<Vec<String>>();

        match self
            .store
            .get_all::<ProductOSOIDCScopeStore>(&ProductOSOIDCScopeStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec!["name".to_string()]),
                Some(product_os_store::Expression::And(
                    Box::new(product_os_store::Expression::EqualTo(
                        "app_id".to_string(),
                        app_id.to_string(),
                    )),
                    Box::new(product_os_store::Expression::In(
                        "name".to_string(),
                        scopes_to_test_vec,
                    )),
                )),
            ))
            .await
        {
            Ok(valid_scopes_to_test) => {
                for valid_scope_to_test in valid_scopes_to_test {
                    for granted_scope in granted_scopes_vec.to_owned() {
                        let mut granted_sub_scope = granted_scope.to_owned();
                        granted_sub_scope.push_str(":");

                        if valid_scope_to_test.name.eq(granted_scope.as_str())
                            || valid_scope_to_test
                                .name
                                .starts_with(granted_sub_scope.as_str())
                        {
                            return Ok(());
                        }
                    }
                }

                Err(())
            }
            Err(_e) => Err(()),
        }
    }

    async fn test_valid_scopes_basic(
        &self,
        app_id: String,
        scopes_to_test: String,
        granted_scopes: Scope,
        sep: Option<&str>,
    ) -> Result<(), ()> {
        let separator = match sep {
            None => " ",
            Some(s) => s,
        };

        let scopes_to_test_vec = scopes_to_test
            .split(separator)
            .collect::<Vec<&str>>()
            .iter()
            .map(|value| {
                return product_os_store::Value::String(value.to_string());
            })
            .collect();

        match self
            .store
            .get_all::<ProductOSOIDCScopeStore>(&ProductOSOIDCScopeStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec!["name".to_string()]),
                Some(product_os_store::Expression::And(
                    Box::new(product_os_store::Expression::EqualTo(
                        "app_id".to_string(),
                        app_id.to_string(),
                    )),
                    Box::new(product_os_store::Expression::In(
                        "name".to_string(),
                        scopes_to_test_vec,
                    )),
                )),
            ))
            .await
        {
            Ok(valid_scopes) => {
                let mut valid_scopes_to_test_string = String::new();
                for valid_scope in valid_scopes {
                    valid_scopes_to_test_string.push_str(valid_scope.name.as_str());
                    valid_scopes_to_test_string.push_str(" ");
                }

                let _ = valid_scopes_to_test_string.trim();

                match Scope::from_str(valid_scopes_to_test_string.as_str()) {
                    Ok(valid_scopes_to_test) => {
                        if valid_scopes_to_test.allow_access(&granted_scopes) {
                            Ok(())
                        } else {
                            Err(())
                        }
                    }
                    Err(_) => Err(()),
                }
            }
            Err(_e) => Err(()),
        }
    }
}
