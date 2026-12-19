//! Local `impl_payload!` macro mirroring `teloxide-core`'s payload & setter generation.

macro_rules! impl_payload {
    (
        $(#[$meta:meta])*
        pub $Method:ident ($Setters:ident) = $api_name:literal => $Output:ty {
            required {
                $(
                    $(#[doc = $req_doc:literal])*
                    $(#[serde($req_serde:meta)])*
                    pub $req_field:ident : $req_ty:ty $([$req_conv:ident])?,
                )*
            }
            $(
                optional {
                    $(
                        $(#[doc = $opt_doc:literal])*
                        $(#[serde($opt_serde:meta)])*
                        pub $opt_field:ident : $opt_ty:ty $([$opt_conv:ident])?,
                    )*
                }
            )?
        }
    ) => {
        $(#[$meta])*
        pub struct $Method {
            $(
                $(#[doc = $req_doc])*
                $(#[serde($req_serde)])*
                pub $req_field: $req_ty,
            )*
            $(
                $(
                    $(#[doc = $opt_doc])*
                    $(#[serde($opt_serde)])*
                    #[serde(skip_serializing_if = "Option::is_none")]
                    pub $opt_field: Option<$opt_ty>,
                )*
            )?
        }

        impl $Method {
            #[allow(clippy::too_many_arguments)]
            pub fn new(
                $( $req_field: impl_payload!(@arg_ty $req_ty $([$req_conv])*) ),*
            ) -> Self {
                Self {
                    $( $req_field: impl_payload!(@conv $req_field $([$req_conv])*), )*
                    $(
                        $( $opt_field: None, )*
                    )?
                }
            }
        }

        impl teloxide::requests::Payload for $Method {
            type Output = $Output;
            const NAME: &'static str = $api_name;
        }

        #[allow(clippy::wrong_self_convention)]
        pub trait $Setters: teloxide::requests::HasPayload<Payload = $Method> + Sized {
            $(
                $(#[doc = $req_doc])*
                fn $req_field(
                    mut self,
                    value: impl_payload!(@arg_ty $req_ty $([$req_conv])*),
                ) -> Self {
                    self.payload_mut().$req_field = impl_payload!(@conv value $([$req_conv])*);
                    self
                }
            )*
            $(
                $(
                    $(#[doc = $opt_doc])*
                    fn $opt_field(
                        mut self,
                        value: impl_payload!(@arg_ty $opt_ty $([$opt_conv])*),
                    ) -> Self {
                        self.payload_mut().$opt_field =
                            Some(impl_payload!(@conv value $([$opt_conv])*));
                        self
                    }
                )*
            )?
        }

        impl<P> $Setters for P where P: teloxide::requests::HasPayload<Payload = $Method> {}
    };

    (@arg_ty $ty:ty [into]) => { impl Into<$ty> };
    (@arg_ty $ty:ty [collect]) => { impl IntoIterator<Item = <$ty as IntoIterator>::Item> };
    (@arg_ty $ty:ty) => { $ty };

    (@conv $val:ident [into]) => { $val.into() };
    (@conv $val:ident [collect]) => { $val.into_iter().collect() };
    (@conv $val:ident) => { $val };
}
