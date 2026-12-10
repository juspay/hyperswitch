use std::collections::BTreeMap;

use common_enums::observability::health_check::HealthComponent;

pub type HealthCheckResponse = BTreeMap<HealthComponent, bool>;
