macro_rules! args_structs {
    (
        $(
            $(#[doc = $sdoc:literal])*
            struct $name:ident {
                $(
                    $(#[doc = $fdoc:literal])*
                    $field:ident : $ty:ty $(= $default:ident)?
                ),* $(,)?
            }
        )*
    ) => {
        $(
            $(#[doc = $sdoc])*
            #[derive(Debug, Deserialize, JsonSchema)]
            #[serde(deny_unknown_fields)]
            pub(super) struct $name {
                $(
                    $(#[doc = $fdoc])*
                    $(#[serde($default)])?
                    pub(super) $field: $ty,
                )*
            }
        )*
    };
}

pub(super) use args_structs;
