//! JSON data loader.
//!
//! Supports two formats:
//! - **JSON array**: a single array of objects `[{...}, {...}, ...]`
//! - **JSON Lines**: one object per line (newline-delimited JSON / NDJSON)

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read};

use crate::core::types::ModelError;
use crate::data::dataset::{
    generate_id, now_timestamp, ColumnData, DataBatch, DataLoader, DataSource, DatasetHandle,
    DatasetSchema, FileFormat,
};
use crate::data::schema::infer_schema;

/// JSON data loader.
///
/// Automatically detects whether input is a JSON array or JSON Lines format.
#[derive(Debug, Clone, Default)]
pub struct JsonLoader;

impl JsonLoader {
    /// Create a new JSON loader.
    pub fn new() -> Self {
        Self
    }

    /// Parse JSON content (array or lines) into column-oriented data.
    fn parse_json<R: Read>(
        reader: R,
        max_rows: Option<usize>,
    ) -> Result<(Vec<String>, Vec<Vec<Option<String>>>), ModelError> {
        let mut buf = String::new();
        let mut buf_reader = BufReader::new(reader);
        buf_reader
            .read_to_string(&mut buf)
            .map_err(|e| ModelError::Io(e))?;

        let trimmed = buf.trim();

        let objects: Vec<serde_json::Map<String, serde_json::Value>> = if trimmed.starts_with('[') {
            // JSON array
            serde_json::from_str(trimmed)
                .map_err(|e| ModelError::InvalidInput(format!("JSON parse error: {e}")))?
        } else {
            // JSON Lines
            let mut objs = Vec::new();
            for (i, line) in trimmed.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some(max) = max_rows {
                    if objs.len() >= max {
                        break;
                    }
                }
                let obj: serde_json::Map<String, serde_json::Value> = serde_json::from_str(line)
                    .map_err(|e| {
                        ModelError::InvalidInput(format!("JSON Lines parse error at line {i}: {e}"))
                    })?;
                objs.push(obj);
            }
            objs
        };

        if objects.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }

        // Apply max_rows to array format too
        let objects = if let Some(max) = max_rows {
            &objects[..objects.len().min(max)]
        } else {
            &objects[..]
        };

        // Collect all unique keys in order
        let mut col_names_set = BTreeSet::new();
        for obj in objects {
            for key in obj.keys() {
                col_names_set.insert(key.clone());
            }
        }
        let col_names: Vec<String> = col_names_set.into_iter().collect();

        // Build column-major data
        let mut columns: Vec<Vec<Option<String>>> = vec![Vec::new(); col_names.len()];
        for obj in objects {
            for (j, name) in col_names.iter().enumerate() {
                let val = obj.get(name).and_then(|v| match v {
                    serde_json::Value::Null => None,
                    serde_json::Value::String(s) => {
                        if s.is_empty() {
                            None
                        } else {
                            Some(s.clone())
                        }
                    }
                    serde_json::Value::Number(n) => Some(n.to_string()),
                    serde_json::Value::Bool(b) => Some(b.to_string()),
                    other => Some(other.to_string()),
                });
                columns[j].push(val);
            }
        }

        Ok((col_names, columns))
    }
}

impl DataLoader for JsonLoader {
    fn load(&self, source: &DataSource) -> Result<DatasetHandle, ModelError> {
        let path = match source {
            DataSource::File {
                path,
                format: FileFormat::Json,
            } => path.clone(),
            DataSource::File { path, .. } => path.clone(),
            _ => {
                return Err(ModelError::InvalidInput(
                    "JsonLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path)?;
        let (col_names, raw_cols) = Self::parse_json(file, None)?;
        let row_count = raw_cols.first().map_or(0, |c| c.len());

        let str_columns: Vec<ColumnData> = raw_cols
            .iter()
            .map(|col| ColumnData::Str(col.clone()))
            .collect();

        let batch = DataBatch {
            columns: str_columns,
            row_count,
        };

        let mut schema = infer_schema(&batch, &col_names);
        for (i, def) in schema.columns.iter_mut().enumerate() {
            if i < col_names.len() {
                def.name = col_names[i].clone();
            }
        }

        // Convert to typed columns
        let typed_data =
            crate::data::loaders::csv_loader::CsvLoader::typed_columns_from_raw(&raw_cols, &schema);

        let name = std::path::Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "unnamed".into());

        Ok(DatasetHandle {
            id: generate_id(),
            name,
            schema,
            row_count,
            source: DataSource::File {
                path,
                format: FileFormat::Json,
            },
            created_at: now_timestamp(),
            data: Some(typed_data),
        })
    }

    fn load_streaming(
        &self,
        source: &DataSource,
        batch_size: usize,
    ) -> Result<Box<dyn Iterator<Item = Result<DataBatch, ModelError>>>, ModelError> {
        let path = match source {
            DataSource::File { path, .. } => path.clone(),
            _ => {
                return Err(ModelError::InvalidInput(
                    "JsonLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path)?;
        let reader = BufReader::new(file);

        // Peek to detect format
        // For streaming, we only support JSON Lines
        struct JsonLinesBatchIter {
            lines: std::io::Lines<BufReader<std::fs::File>>,
            batch_size: usize,
            done: bool,
        }

        impl Iterator for JsonLinesBatchIter {
            type Item = Result<DataBatch, ModelError>;

            fn next(&mut self) -> Option<Self::Item> {
                if self.done {
                    return None;
                }

                let mut objects: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();

                for _ in 0..self.batch_size {
                    match self.lines.next() {
                        Some(Ok(line)) => {
                            let trimmed = line.trim().to_string();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match serde_json::from_str(&trimmed) {
                                Ok(obj) => objects.push(obj),
                                Err(e) => {
                                    return Some(Err(ModelError::InvalidInput(format!(
                                        "JSON Lines parse error: {e}"
                                    ))))
                                }
                            }
                        }
                        Some(Err(e)) => return Some(Err(ModelError::Io(e))),
                        None => {
                            self.done = true;
                            break;
                        }
                    }
                }

                if objects.is_empty() {
                    return None;
                }

                let mut all_keys = BTreeSet::new();
                for obj in &objects {
                    for key in obj.keys() {
                        all_keys.insert(key.clone());
                    }
                }
                let col_names: Vec<String> = all_keys.into_iter().collect();

                let row_count = objects.len();
                let mut columns: Vec<ColumnData> = Vec::new();
                for name in &col_names {
                    let col: Vec<Option<String>> = objects
                        .iter()
                        .map(|obj| {
                            obj.get(name).and_then(|v| match v {
                                serde_json::Value::Null => None,
                                serde_json::Value::String(s) if s.is_empty() => None,
                                serde_json::Value::String(s) => Some(s.clone()),
                                serde_json::Value::Number(n) => Some(n.to_string()),
                                serde_json::Value::Bool(b) => Some(b.to_string()),
                                other => Some(other.to_string()),
                            })
                        })
                        .collect();
                    columns.push(ColumnData::Str(col));
                }

                Some(Ok(DataBatch { columns, row_count }))
            }
        }

        Ok(Box::new(JsonLinesBatchIter {
            lines: reader.lines(),
            batch_size,
            done: false,
        }))
    }

    fn infer_schema(
        &self,
        source: &DataSource,
        sample_size: usize,
    ) -> Result<DatasetSchema, ModelError> {
        let path = match source {
            DataSource::File { path, .. } => path.clone(),
            _ => {
                return Err(ModelError::InvalidInput(
                    "JsonLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path)?;
        let (col_names, raw_cols) = Self::parse_json(file, Some(sample_size))?;
        let row_count = raw_cols.first().map_or(0, |c| c.len());

        let str_columns: Vec<ColumnData> = raw_cols
            .iter()
            .map(|col| ColumnData::Str(col.clone()))
            .collect();

        let batch = DataBatch {
            columns: str_columns,
            row_count,
        };

        let mut schema = infer_schema(&batch, &col_names);
        for (i, def) in schema.columns.iter_mut().enumerate() {
            if i < col_names.len() {
                def.name = col_names[i].clone();
            }
        }

        Ok(schema)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_temp_json(content: &str, suffix: &str) -> String {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("test_json_{}_{suffix}.json", std::process::id()));
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        path.to_string_lossy().to_string()
    }

    #[test]
    fn test_json_array_load() {
        let data = r#"[
            {"name": "Alice", "age": 30, "score": 95.5},
            {"name": "Bob", "age": 25, "score": 87.3},
            {"name": "Charlie", "age": 35, "score": 92.1}
        ]"#;
        let path = write_temp_json(data, "array");
        let loader = JsonLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Json,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 3);
        assert_eq!(handle.schema.columns.len(), 3);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_json_lines_load() {
        let data = r#"{"name": "Alice", "age": 30, "score": 95.5}
{"name": "Bob", "age": 25, "score": 87.3}
{"name": "Charlie", "age": 35, "score": 92.1}"#;
        let path = write_temp_json(data, "lines");
        let loader = JsonLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Json,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 3);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_json_infer_schema() {
        let data = r#"[{"x": 1.0, "y": 2, "label": "cat"}, {"x": 3.0, "y": 4, "label": "dog"}]"#;
        let path = write_temp_json(data, "schema");
        let loader = JsonLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Json,
        };
        let schema = DataLoader::infer_schema(&loader, &source, 100).unwrap();
        assert_eq!(schema.columns.len(), 3);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_json_streaming() {
        let data = r#"{"a": 1, "b": 2}
{"a": 3, "b": 4}
{"a": 5, "b": 6}
{"a": 7, "b": 8}
{"a": 9, "b": 10}"#;
        let path = write_temp_json(data, "stream");
        let loader = JsonLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Json,
        };
        let batches: Vec<_> = loader.load_streaming(&source, 2).unwrap().collect();
        let total_rows: usize = batches.iter().map(|b| b.as_ref().unwrap().row_count).sum();
        assert_eq!(total_rows, 5);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_json_with_nulls() {
        let data = r#"[{"a": 1, "b": null}, {"a": null, "b": "hello"}]"#;
        let path = write_temp_json(data, "nulls");
        let loader = JsonLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Json,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 2);
        let has_nullable = handle.schema.columns.iter().any(|c| c.nullable);
        assert!(has_nullable);
        std::fs::remove_file(&path).ok();
    }
}
