use crate::{driver::identifier, error::AppError, postgres::table::Column, profiles::Engine};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ColumnRuleGroup {
    pub column: String,
    pub rules: Vec<ColumnRule>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ValueType {
    Text,
    Number,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ColumnRule {
    IsNull,
    IsEmpty,
    OneOf {
        values: Vec<String>,
    },
    Eq {
        value: String,
    },
    Ne {
        value: String,
    },
    Contains {
        value: String,
    },
    StartsWith {
        value: String,
    },
    Lt {
        value: String,
        #[serde(rename = "type")]
        kind: ValueType,
    },
    Lte {
        value: String,
        #[serde(rename = "type")]
        kind: ValueType,
    },
    Gt {
        value: String,
        #[serde(rename = "type")]
        kind: ValueType,
    },
    Gte {
        value: String,
        #[serde(rename = "type")]
        kind: ValueType,
    },
    Between {
        lower: String,
        upper: String,
        #[serde(rename = "type")]
        kind: ValueType,
    },
}

fn invalid() -> AppError {
    AppError::new(
        "column_filter",
        "Choose available columns and valid filters with up to 100 values per column.",
        false,
    )
}

fn number(value: &str) -> bool {
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let mut parts = unsigned.split(['e', 'E']);
    let mantissa = parts.next().unwrap_or_default();
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    !whole.is_empty()
        && whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
        && value.len() <= 256
        && value.parse::<f64>().is_ok_and(f64::is_finite)
        && parts.next().is_none_or(|exponent| {
            exponent
                .parse::<i16>()
                .is_ok_and(|exponent| exponent.unsigned_abs() <= 1024)
        })
        && parts.next().is_none()
}

fn numeric_column(column: &Column) -> bool {
    let data_type = column.data_type.to_ascii_lowercase();
    matches!(
        data_type.split([' ', '(']).next().unwrap_or_default(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "serial"
            | "bigserial"
            | "smallserial"
            | "uint2"
            | "uint4"
            | "uint8"
            | "int2"
            | "int4"
            | "int8"
            | "numeric"
            | "decimal"
            | "double"
            | "float"
            | "float4"
            | "float8"
            | "real"
            | "number"
    )
}

impl ColumnRule {
    fn operands(&self) -> &[String] {
        match self {
            Self::OneOf { values } => values,
            Self::Eq { value }
            | Self::Ne { value }
            | Self::Contains { value }
            | Self::StartsWith { value }
            | Self::Lt { value, .. }
            | Self::Lte { value, .. }
            | Self::Gt { value, .. }
            | Self::Gte { value, .. } => std::slice::from_ref(value),
            _ => &[],
        }
    }

    fn values(&self) -> impl Iterator<Item = &str> {
        self.operands().iter().map(String::as_str).chain(
            match self {
                Self::Between { lower, upper, .. } => Some([lower.as_str(), upper.as_str()]),
                _ => None,
            }
            .into_iter()
            .flatten(),
        )
    }

    fn number_kind(&self) -> bool {
        matches!(
            self,
            Self::Lt {
                kind: ValueType::Number,
                ..
            } | Self::Lte {
                kind: ValueType::Number,
                ..
            } | Self::Gt {
                kind: ValueType::Number,
                ..
            } | Self::Gte {
                kind: ValueType::Number,
                ..
            } | Self::Between {
                kind: ValueType::Number,
                ..
            }
        )
    }

    pub(crate) fn validate(&self) -> bool {
        !matches!(self, Self::OneOf { values } if values.is_empty() || values.len() > 100)
            && self.values().all(|value| {
                value.len() <= 65_536
                    && !value.contains('\0')
                    && (!self.number_kind() || number(value))
            })
    }

    fn sql<'a>(
        &'a self,
        engine: Engine,
        field: &str,
        bind: &mut impl FnMut(&'a str) -> String,
    ) -> String {
        let text = match engine {
            Engine::Postgres => format!("{field}::pg_catalog.text COLLATE \"C\""),
            Engine::Mysql => format!("CAST(CAST({field} AS CHAR CHARACTER SET utf8mb4) AS BINARY)"),
            Engine::Sqlite => format!("CAST({field} AS TEXT) COLLATE BINARY"),
        };
        let text_argument = |parameter: &str| match engine {
            Engine::Mysql => format!("CAST({parameter} AS BINARY)"),
            _ => parameter.to_owned(),
        };
        let operand = if self.number_kind() {
            match engine {
                Engine::Postgres => format!("{field}::pg_catalog.numeric"),
                _ => field.to_owned(),
            }
        } else {
            text.clone()
        };
        let parameter = |parameter: &str| {
            if self.number_kind() {
                match engine {
                    Engine::Postgres => format!("{parameter}::pg_catalog.text::pg_catalog.numeric"),
                    Engine::Mysql => format!("CAST({parameter} AS DECIMAL(65, 30))"),
                    Engine::Sqlite => format!("CAST({parameter} AS NUMERIC)"),
                }
            } else {
                text_argument(parameter)
            }
        };
        let predicate = match self {
            Self::IsNull => format!("{field} IS NULL"),
            Self::IsEmpty => format!("{text} = ''"),
            Self::Eq { value } => format!("{operand} = {}", parameter(&bind(value))),
            Self::Ne { value } => format!("{operand} <> {}", parameter(&bind(value))),
            Self::Lt { value, .. } => format!("{operand} < {}", parameter(&bind(value))),
            Self::Lte { value, .. } => format!("{operand} <= {}", parameter(&bind(value))),
            Self::Gt { value, .. } => format!("{operand} > {}", parameter(&bind(value))),
            Self::Gte { value, .. } => format!("{operand} >= {}", parameter(&bind(value))),
            Self::Between { lower, upper, .. } => format!(
                "{operand} BETWEEN {} AND {}",
                parameter(&bind(lower)),
                parameter(&bind(upper))
            ),
            Self::OneOf { values } => {
                let arguments: Vec<_> =
                    values.iter().map(|value| parameter(&bind(value))).collect();
                format!("{operand} IN ({})", arguments.join(", "))
            }
            Self::Contains { value } | Self::StartsWith { value } => {
                let needle = text_argument(&bind(value));
                let position = match engine {
                    Engine::Postgres => format!("pg_catalog.strpos({text}, {needle})"),
                    Engine::Mysql => format!("LOCATE({needle}, {text})"),
                    Engine::Sqlite => format!("instr({text}, {needle})"),
                };
                if matches!(self, Self::StartsWith { .. }) {
                    format!("{position} = 1")
                } else {
                    format!("{position} > 0")
                }
            }
        };
        if engine == Engine::Sqlite && self.number_kind() {
            format!("(typeof({field}) IN ('integer', 'real') AND {predicate})")
        } else {
            predicate
        }
    }
}

pub(crate) fn predicates<'a>(
    engine: Engine,
    columns: &[Column],
    rules: &'a [ColumnRuleGroup],
    bind: &mut impl FnMut(&'a str) -> String,
) -> Result<Vec<String>, AppError> {
    if rules.len() > 16 {
        return Err(invalid());
    }
    let mut used = HashSet::new();
    let mut total_bytes = 0;
    let mut groups = Vec::new();
    for group in rules {
        let column = columns
            .iter()
            .find(|column| column.name == group.column && column.input_type.is_some())
            .ok_or_else(invalid)?;
        let selected = group
            .rules
            .iter()
            .map(|rule| match rule {
                ColumnRule::OneOf { values } => values.len(),
                _ => 0,
            })
            .sum::<usize>();
        total_bytes += group
            .rules
            .iter()
            .flat_map(ColumnRule::values)
            .map(str::len)
            .sum::<usize>();
        if !used.insert(&column.name)
            || group.rules.is_empty()
            || group.rules.len() > 8
            || selected > 100
            || total_bytes > 256 * 1024
            || group
                .rules
                .iter()
                .any(|rule| !rule.validate() || (rule.number_kind() && !numeric_column(column)))
        {
            return Err(invalid());
        }
        let name = identifier(engine, &column.name);
        let field = if engine == Engine::Postgres {
            format!("r.{name}")
        } else {
            name
        };
        let predicates: Vec<_> = group
            .rules
            .iter()
            .map(|rule| rule.sql(engine, &field, bind))
            .collect();
        groups.push(format!("({})", predicates.join(" OR ")));
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a01_filters_bind_values_and_group_by_column() {
        let columns = ["city", "amount"].map(|name| Column {
            name: name.into(),
            data_type: if name == "amount" { "bigint" } else { "text" }.into(),
            type_oid: 0,
            input_type: Some("text".into()),
            nullable: true,
            editable: true,
            has_default: false,
        });
        let groups = [
            ColumnRuleGroup {
                column: "city".into(),
                rules: vec![
                    ColumnRule::Contains {
                        value: "O'Reilly%_".into(),
                    },
                    ColumnRule::IsNull,
                ],
            },
            ColumnRuleGroup {
                column: "amount".into(),
                rules: vec![ColumnRule::Gt {
                    value: "9223372036854775806".into(),
                    kind: ValueType::Number,
                }],
            },
        ];
        for engine in [Engine::Sqlite, Engine::Mysql, Engine::Postgres] {
            let mut values = Vec::new();
            let result = predicates(engine, &columns, &groups, &mut |value| {
                values.push(value);
                "?".into()
            })
            .unwrap();
            assert_eq!(result.len(), 2);
            assert!(result[0].contains(" OR "));
            assert!(
                result
                    .iter()
                    .all(|sql| !sql.contains("O'Reilly") && !sql.contains("9223372036854775806"))
            );
            assert_eq!(values, ["O'Reilly%_", "9223372036854775806"]);
        }
    }
}
