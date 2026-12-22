use quote::quote;
use syn::{Data, DeriveInput, Fields, GenericArgument, PathArguments, Type};

fn option_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    match args.args.first()? {
        GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

pub(crate) fn mongo_document_derive(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "MongoDocument only supports structs",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "MongoDocument only supports structs with named fields",
        ));
    };

    let has_table = table_name(&input)?.map(|table| {
        quote! {
            #[cfg(all(not(feature = "postgres"), feature = "v1"))]
            #[automatically_derived]
            impl #impl_generics crate::backend::HasTable for #name #ty_generics #where_clause {
                type Table = crate::backend::schema::#table::table;
                fn table() -> Self::Table {
                    crate::backend::schema::#table::table
                }
            }
            #[cfg(all(not(feature = "postgres"), feature = "v2"))]
            #[automatically_derived]
            impl #impl_generics crate::backend::HasTable for #name #ty_generics #where_clause {
                type Table = crate::backend::schema_v2::#table::table;
                fn table() -> Self::Table {
                    crate::backend::schema_v2::#table::table
                }
            }
        }
    });

    let mut encode = Vec::new();
    let mut decode = Vec::new();
    let mut changeset = Vec::new();
    let mut projection = Vec::new();

    for field in &fields.named {
        let Some(ident) = field.ident.as_ref() else {
            continue;
        };
        // Keep a field's `#[cfg(...)]` on every statement that touches it.
        let cfgs: Vec<_> = field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("cfg"))
            .collect();
        let column = ident.to_string();
        let ty = &field.ty;

        projection.push(quote! {
            #(#cfgs)*
            projection.insert(#column, 1_i32);
        });
        encode.push(quote! {
            #(#cfgs)*
            document.insert(#column, (&&crate::mongo::Field(&self.#ident)).mongo_encode(#column)?);
        });
        decode.push(quote! {
            #(#cfgs)*
            #ident: (&&crate::mongo::Decode::<#ty>::new()).mongo_decode(document.remove(#column), #column)?,
        });

        // diesel `AsChangeset`: `None` leaves the column alone, `Some(None)` writes NULL, and a
        // field that is not an `Option` is always written.
        changeset.push(if option_inner(ty).is_none() {
            quote! {
                #(#cfgs)*
                set.insert(#column, (&&crate::mongo::Field(&self.#ident)).mongo_encode(#column)?);
            }
        } else {
            // `Some(None)` encodes the inner `None` as BSON null.
            quote! {
                #(#cfgs)*
                if let Some(value) = &self.#ident {
                    set.insert(#column, (&&crate::mongo::Field(value)).mongo_encode(#column)?);
                }
            }
        });
    }

    Ok(quote! {
        #has_table

        #[automatically_derived]
        impl #impl_generics crate::mongo::MongoDocument for #name #ty_generics #where_clause {
            fn to_document(&self) -> crate::mongo::CodecResult<crate::mongo::bson::Document> {
                #[allow(unused_imports)]
                use crate::mongo::{ExactEncode as _, SerdeEncode as _};
                let mut document = crate::mongo::bson::Document::new();
                #(#encode)*
                Ok(document)
            }

            fn from_document(
                mut document: crate::mongo::bson::Document,
            ) -> crate::mongo::CodecResult<Self> {
                #[allow(unused_imports)]
                use crate::mongo::{ExactDecode as _, SerdeDecode as _};
                Ok(Self { #(#decode)* })
            }

            fn projection() -> crate::mongo::bson::Document {
                let mut projection = crate::mongo::bson::Document::new();
                #(#projection)*
                projection
            }

            fn to_changeset(&self) -> crate::mongo::CodecResult<crate::mongo::bson::Document> {
                #[allow(unused_imports)]
                use crate::mongo::{ExactEncode as _, SerdeEncode as _};
                let mut set = crate::mongo::bson::Document::new();
                #(#changeset)*
                Ok(set)
            }
        }
    })
}

/// The `table_name` in a struct's `#[diesel(...)]`, if it has one.
fn table_name(input: &DeriveInput) -> syn::Result<Option<syn::Ident>> {
    let mut table = None;
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("diesel")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("table_name") {
                let path: syn::Path = meta.value()?.parse()?;
                table = path.segments.last().map(|segment| segment.ident.clone());
            } else if meta.input.peek(syn::token::Paren) {
                // Skip other options, such as `primary_key(...)` and `key = value`.
                let _: proc_macro2::Group = meta.input.parse()?;
            } else if meta.input.peek(syn::Token![=]) {
                let _: syn::Expr = meta.value()?.parse()?;
            }
            Ok(())
        })?;
    }
    Ok(table)
}
