#![allow(clippy::panic_in_result_fn)]
use common_utils::{errors::PercentageError, types::Percentage};
const PRECISION_2: u8 = 2;
const PRECISION_0: u8 = 0;

#[test]
fn invalid_range_more_than_100() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("100.01".to_string());
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(
            *err.current_context(),
            PercentageError::InvalidPercentageValue
        )
    }
    Ok(())
}
#[test]
fn invalid_range_less_than_0() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("-0.01".to_string());
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(
            *err.current_context(),
            PercentageError::InvalidPercentageValue
        )
    }
    Ok(())
}

#[test]
fn invalid_string() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("-0.01ed".to_string());
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(
            *err.current_context(),
            PercentageError::InvalidPercentageValue
        )
    }
    Ok(())
}

#[test]
fn valid_range() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("2.22".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 2.22)
    }

    let percentage = Percentage::<PRECISION_2>::from_string("0.05".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 0.05)
    }

    let percentage = Percentage::<PRECISION_2>::from_string("100.0".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 100.0)
    }
    Ok(())
}
#[test]
fn valid_precision() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("2.2".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 2.2)
    }

    let percentage = Percentage::<PRECISION_2>::from_string("2.20000".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 2.2)
    }

    let percentage = Percentage::<PRECISION_0>::from_string("2.0".to_string());
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 2.0)
    }

    Ok(())
}

#[test]
fn invalid_precision() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let percentage = Percentage::<PRECISION_2>::from_string("2.221".to_string());
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(
            *err.current_context(),
            PercentageError::InvalidPercentageValue
        )
    }
    Ok(())
}

#[test]
fn deserialization_test_ok() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut decimal = 0;
    let mut integer = 0;
    // check for all percentage values from 0 to 100
    while integer <= 100 {
        let json_string = format!(
            r#"
            {{
                "percentage" : {integer}.{decimal}
            }}
        "#,
        );
        let percentage = serde_json::from_str::<Percentage<PRECISION_2>>(&json_string);
        assert!(percentage.is_ok());
        if let Ok(percentage) = percentage {
            assert_eq!(
                percentage.get_percentage(),
                format!("{integer}.{decimal}")
                    .parse::<f64>()
                    .unwrap_or_default()
            )
        }
        if integer == 100 {
            break;
        }
        decimal += 1;
        if decimal == 100 {
            decimal = 0;
            integer += 1;
        }
    }

    let json_string = r#"
        {
            "percentage" : 18.7
        }
    "#;
    let percentage = serde_json::from_str::<Percentage<PRECISION_2>>(json_string);
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 18.7)
    }

    let json_string = r#"
        {
            "percentage" : 12.0
        }
    "#;
    let percentage = serde_json::from_str::<Percentage<PRECISION_0>>(json_string);
    assert!(percentage.is_ok());
    if let Ok(percentage) = percentage {
        assert_eq!(percentage.get_percentage(), 12.0)
    }
    Ok(())
}

#[test]
fn deserialization_test_err() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // invalid percentage precision
    let json_string = r#"
        {
            "percentage" : 12.4
        }
    "#;
    let percentage = serde_json::from_str::<Percentage<PRECISION_0>>(json_string);
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(err.to_string(), "invalid value: percentage value 12.4, expected value should be a float between 0 to 100 and precise to only upto 0 decimal digits at line 4 column 9".to_string())
    }

    // invalid percentage value
    let json_string = r#"
        {
            "percentage" : 123.42
        }
    "#;
    let percentage = serde_json::from_str::<Percentage<PRECISION_2>>(json_string);
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(err.to_string(), "invalid value: percentage value 123.42, expected value should be a float between 0 to 100 and precise to only upto 2 decimal digits at line 4 column 9".to_string())
    }

    // missing percentage field
    let json_string = r#"
        {
            "percent": 22.0
        }
    "#;
    let percentage = serde_json::from_str::<Percentage<PRECISION_2>>(json_string);
    assert!(percentage.is_err());
    if let Err(err) = percentage {
        assert_eq!(
            err.to_string(),
            "missing field `percentage` at line 4 column 9".to_string()
        )
    }
    Ok(())
}

#[test]
fn scientific_notation_precision_validation() -> Result<(), Box<dyn std::error::Error + Send + Sync>>
{
    for (value, expected) in [
        ("1.2e-1", 0.12),
        ("1.2E-1", 0.12),
        ("1.23e1", 12.3),
        ("1.23e+1", 12.3),
        ("0.0001e2", 0.01),
        ("100e-2", 1.0),
        ("100e0", 100.0),
        ("1e2", 100.0),
        ("12.3400e0", 12.34),
        ("1234e-2", 12.34),
        ("0e9999999999999999999999999999999999999999", 0.0),
        ("0.00e-9999999999999999999999999999999999999999", 0.0),
    ] {
        let percentage = Percentage::<PRECISION_2>::from_string(value.to_string())?;
        assert_eq!(percentage.get_percentage(), expected, "value: {value}");
    }

    for value in ["100e-2", "1.20e1", "1e2"] {
        let percentage = Percentage::<PRECISION_0>::from_string(value.to_string())?;
        assert!(percentage.get_percentage().is_finite(), "value: {value}");
    }

    for value in [
        "1e-5",
        "1E-5",
        "1e-3",
        "1.23e-1",
        "1234e-3",
        "0.0001e1",
        "1e-100",
        "1e-9999999999999999999999999999999999999999",
        "1.2e-9999999999999999999999999999999999999999",
        "-1e-5",
        "1.01e2",
        "1e3",
        "1e9999999999999999999999999999999999999999",
    ] {
        let percentage = Percentage::<PRECISION_2>::from_string(value.to_string());
        assert!(percentage.is_err(), "expected error for value: {value}");
        if let Err(err) = percentage {
            assert_eq!(
                *err.current_context(),
                PercentageError::InvalidPercentageValue,
                "value: {value}"
            );
        }
    }

    for value in ["5e-1", "100e-3", "100.0e-3", "1e-1"] {
        let percentage = Percentage::<PRECISION_0>::from_string(value.to_string());
        assert!(percentage.is_err(), "expected error for value: {value}");
    }

    Ok(())
}

#[test]
fn deserialization_scientific_notation() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let valid = serde_json::from_str::<Percentage<PRECISION_2>>(r#"{"percentage": 1.2e-1}"#)?;
    assert_eq!(valid.get_percentage(), 0.12);

    for invalid_json in [
        r#"{"percentage": 1e-5}"#,
        r#"{"percentage": 1e-100}"#,
        r#"{"percentage": -1e-5}"#,
        r#"{"percentage": 1.01e2}"#,
    ] {
        let percentage = serde_json::from_str::<Percentage<PRECISION_2>>(invalid_json);
        assert!(
            percentage.is_err(),
            "expected error for json: {invalid_json}"
        );
    }
    Ok(())
}
