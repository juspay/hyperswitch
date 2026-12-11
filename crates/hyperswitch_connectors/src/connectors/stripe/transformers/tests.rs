use std::borrow::Cow;

use common_enums::{CountryAlpha2, Currency};
use common_utils::types::{AmountConvertor, MinorUnit, MinorUnitInConnectorDecimals};
use hyperswitch_interfaces::errors::ConnectorError;
use hyperswitch_masking::Secret;

use crate::connectors::stripe::transformers::{
    validate_shipping_address_against_payment_method, StripeCurrencyDecimals,
    StripePaymentMethodType, StripeShippingAddress, STRIPE_AMOUNT_CONVERTOR,
};

#[test]
fn should_return_ok() {
    // Arrange
    let stripe_shipping_address = create_stripe_shipping_address(
        "name".to_string(),
        Some("line1".to_string()),
        Some(CountryAlpha2::AD),
        Some("zip".to_string()),
    );

    let payment_method = &StripePaymentMethodType::AfterpayClearpay;

    //Act
    let result = validate_shipping_address_against_payment_method(
        &Some(stripe_shipping_address),
        Some(payment_method),
    );

    // Assert
    assert!(result.is_ok());
}

#[test]
fn should_return_err_for_empty_line1() {
    // Arrange
    let stripe_shipping_address = create_stripe_shipping_address(
        "name".to_string(),
        None,
        Some(CountryAlpha2::AD),
        Some("zip".to_string()),
    );

    let payment_method = &StripePaymentMethodType::AfterpayClearpay;

    //Act
    let result = validate_shipping_address_against_payment_method(
        &Some(stripe_shipping_address),
        Some(payment_method),
    );

    // Assert
    assert!(result.is_err());
    let missing_fields = get_missing_fields(result.unwrap_err().current_context()).to_owned();
    assert_eq!(missing_fields.len(), 1);
    assert_eq!(*missing_fields.first().unwrap(), "shipping.address.line1");
}

#[test]
fn should_return_err_for_empty_country() {
    // Arrange
    let stripe_shipping_address = create_stripe_shipping_address(
        "name".to_string(),
        Some("line1".to_string()),
        None,
        Some("zip".to_string()),
    );

    let payment_method = &StripePaymentMethodType::AfterpayClearpay;

    //Act
    let result = validate_shipping_address_against_payment_method(
        &Some(stripe_shipping_address),
        Some(payment_method),
    );

    // Assert
    assert!(result.is_err());
    let missing_fields = get_missing_fields(result.unwrap_err().current_context()).to_owned();
    assert_eq!(missing_fields.len(), 1);
    assert_eq!(*missing_fields.first().unwrap(), "shipping.address.country");
}

#[test]
fn should_return_err_for_empty_zip() {
    // Arrange
    let stripe_shipping_address = create_stripe_shipping_address(
        "name".to_string(),
        Some("line1".to_string()),
        Some(CountryAlpha2::AD),
        None,
    );
    let payment_method = &StripePaymentMethodType::AfterpayClearpay;

    //Act
    let result = validate_shipping_address_against_payment_method(
        &Some(stripe_shipping_address),
        Some(payment_method),
    );

    // Assert
    assert!(result.is_err());
    let missing_fields = get_missing_fields(result.unwrap_err().current_context()).to_owned();
    assert_eq!(missing_fields.len(), 1);
    assert_eq!(*missing_fields.first().unwrap(), "shipping.address.zip");
}

#[test]
fn should_return_error_when_missing_multiple_fields() {
    // Arrange
    let expected_missing_field_names: Vec<&str> =
        vec!["shipping.address.zip", "shipping.address.country"];
    let stripe_shipping_address =
        create_stripe_shipping_address("name".to_string(), Some("line1".to_string()), None, None);
    let payment_method = &StripePaymentMethodType::AfterpayClearpay;

    //Act
    let result = validate_shipping_address_against_payment_method(
        &Some(stripe_shipping_address),
        Some(payment_method),
    );

    // Assert
    assert!(result.is_err());
    let missing_fields = get_missing_fields(result.unwrap_err().current_context()).to_owned();
    for field in missing_fields {
        assert!(expected_missing_field_names.contains(&field.as_ref()));
    }
}

#[test]
fn should_write_amounts_in_stripe_currency_decimals() {
    let payouts = MinorUnitInConnectorDecimals::new(StripeCurrencyDecimals::Payouts);
    let convert = |amount: i64, currency: Currency| {
        STRIPE_AMOUNT_CONVERTOR.convert(MinorUnit::new(amount), currency)
    };

    // UGX is written with two decimals: 5 UGX is `500`
    assert_eq!(convert(5, Currency::UGX).unwrap(), MinorUnit::new(500));
    assert_eq!(
        STRIPE_AMOUNT_CONVERTOR
            .convert_back(MinorUnit::new(500), Currency::UGX)
            .unwrap(),
        MinorUnit::new(5)
    );
    assert!(STRIPE_AMOUNT_CONVERTOR
        .convert_back(MinorUnit::new(550), Currency::UGX)
        .is_err());

    // ISK takes whole units only
    assert_eq!(convert(1000, Currency::ISK).unwrap(), MinorUnit::new(1000));
    assert!(convert(1045, Currency::ISK).is_err());

    // HUF and TWD take whole units only for payouts
    for currency in [Currency::HUF, Currency::TWD] {
        assert_eq!(convert(1045, currency).unwrap(), MinorUnit::new(1045));
        assert!(payouts.convert(MinorUnit::new(1045), currency).is_err());
        assert_eq!(
            payouts.convert(MinorUnit::new(1000), currency).unwrap(),
            MinorUnit::new(1000)
        );
    }

    // Other currencies are unchanged
    assert_eq!(convert(1045, Currency::USD).unwrap(), MinorUnit::new(1045));
    assert_eq!(convert(5, Currency::JPY).unwrap(), MinorUnit::new(5));
    assert_eq!(
        payouts
            .convert(MinorUnit::new(1045), Currency::USD)
            .unwrap(),
        MinorUnit::new(1045)
    );
}

fn get_missing_fields(connector_error: &ConnectorError) -> Vec<Cow<'static, str>> {
    if let ConnectorError::MissingRequiredFields { field_names } = connector_error {
        return field_names.to_vec();
    }

    vec![]
}

fn create_stripe_shipping_address(
    name: String,
    line1: Option<String>,
    country: Option<CountryAlpha2>,
    zip: Option<String>,
) -> StripeShippingAddress {
    StripeShippingAddress {
        name: Some(Secret::new(name)),
        line1: line1.map(Secret::new),
        country,
        zip: zip.map(Secret::new),
        city: Some(String::from("city")),
        line2: Some(Secret::new(String::from("line2"))),
        state: Some(Secret::new(String::from("state"))),
        phone: Some(Secret::new(String::from("pbone number"))),
    }
}
