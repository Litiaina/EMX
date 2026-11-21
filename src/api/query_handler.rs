use data_encoding::BASE64;
use rusqlite::types::ValueRef;
use serde_json::{Value, json};

#[cfg(test)]
use crate::{
    api::api_error::SqliteQueryError,
    db::connector::{SqliteDatabaseError, with_sql_connection},
};

#[cfg(not(test))]
use crate::{
    api::api_error::SqliteQueryError,
    db::connector::{SqliteDatabaseError, with_sql_connection},
};

pub async fn execute_sql_qeury(query: String) -> SqliteQueryError {
    let database_result =
        tokio::task::spawn_blocking(move || -> Result<Value, SqliteDatabaseError> {
            with_sql_connection(|connection| {
                let mut statement = connection.prepare(&query)?;

                if !statement.readonly() {
                    return Err(rusqlite::Error::InvalidQuery);
                }

                let column_count = statement.column_count();

                if column_count > 0 {
                    let columns = statement
                        .column_names()
                        .into_iter()
                        .map(ToString::to_string)
                        .collect::<Vec<String>>();

                    let mut query_rows = statement.query([])?;
                    let mut rows = Vec::new();

                    while let Some(row) = query_rows.next()? {
                        let mut values = Vec::with_capacity(column_count);

                        for index in 0..column_count {
                            let value = row.get_ref(index)?;
                            values.push(sqlite_value_to_json(value));
                        }

                        rows.push(values);
                    }

                    Ok(json!({
                        "columns": columns,
                        "row_count": rows.len(),
                        "rows": rows
                    }))
                } else {
                    let rows_affected = statement.execute([])?;

                    Ok(json!({
                        "rows_affected": rows_affected
                    }))
                }
            })
        })
        .await;

    match database_result {
        Ok(Ok(result)) => SqliteQueryError::Result(result),
        Ok(Err(SqliteDatabaseError::Sqlite(rusqlite::Error::SqliteFailure(error, message)))) => {
            SqliteQueryError::Error(json!({
                "error": {
                    "message": message,
                    "code": error.extended_code & 0xFF,
                    "extended_code": error.extended_code
                }
            }))
        }
        Ok(Err(error)) => SqliteQueryError::BadRequest(error.to_string()),
        Err(error) => {
            crate::report_error!(
                format!("query execution blocking task failed: {}", error),
                "function",
                "execute_query()"
            );
            SqliteQueryError::InternalError
        }
    }
}

fn sqlite_value_to_json(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => {
            json!({
                "type": "null",
                "value": null
            })
        }

        ValueRef::Integer(value) => {
            json!({
                "type": "integer",
                "value": value.to_string()
            })
        }

        ValueRef::Real(value) => {
            json!({
                "type": "real",
                "value": value.to_string()
            })
        }

        ValueRef::Text(value) => match std::str::from_utf8(value) {
            Ok(text) => {
                json!({
                    "type": "text",
                    "value": text
                })
            }

            Err(_) => {
                json!({
                    "type": "text",
                    "encoding": "base64",
                    "value": BASE64.encode(value)
                })
            }
        },

        ValueRef::Blob(value) => {
            json!({
                "type": "blob",
                "encoding": "base64",
                "value": BASE64.encode(value)
            })
        }
    }
}
