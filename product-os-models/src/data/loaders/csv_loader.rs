//! CSV data loader.
//!
//! Uses the `csv` crate with configurable delimiter, header detection,
//! and flexible type inference.

use std::io::Read;

use crate::core::types::ModelError;
use crate::data::dataset::{
    generate_id, now_timestamp, ColumnData, DataBatch, DataLoader, DataSource, DatasetHandle,
    DatasetSchema, FileFormat,
};
use crate::data::schema::infer_schema;

/// CSV loader with configurable options.
#[derive(Debug, Clone)]
pub struct CsvLoader {
    /// Field delimiter (default: `b','`).
    pub delimiter: u8,
    /// Whether the first row contains headers (default: `true`).
    pub has_headers: bool,
}

impl Default for CsvLoader {
    fn default() -> Self {
        Self {
            delimiter: b',',
            has_headers: true,
        }
    }
}

impl CsvLoader {
    /// Create a new CSV loader with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the field delimiter.
    pub fn with_delimiter(mut self, delimiter: u8) -> Self {
        self.delimiter = delimiter;
        self
    }

    /// Set whether the file has headers.
    pub fn with_headers(mut self, has_headers: bool) -> Self {
        self.has_headers = has_headers;
        self
    }

    /// Read all records from a reader into column-oriented data.
    fn read_all<R: Read>(
        &self,
        reader: R,
        max_rows: Option<usize>,
    ) -> Result<(Vec<String>, Vec<Vec<Option<String>>>), ModelError> {
        let mut csv_reader = csv::ReaderBuilder::new()
            .delimiter(self.delimiter)
            .has_headers(self.has_headers)
            .flexible(true)
            .from_reader(reader);

        // Get headers
        let headers: Vec<String> = if self.has_headers {
            csv_reader
                .headers()
                .map_err(|e| ModelError::InvalidInput(format!("CSV header error: {e}")))?
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            Vec::new()
        };

        // Read records into row-major form first
        let mut rows: Vec<Vec<Option<String>>> = Vec::new();
        let mut n_cols = headers.len();

        for (i, result) in csv_reader.records().enumerate() {
            if let Some(max) = max_rows {
                if i >= max {
                    break;
                }
            }
            let record = result.map_err(|e| {
                ModelError::InvalidInput(format!("CSV parse error at row {i}: {e}"))
            })?;
            if n_cols == 0 {
                n_cols = record.len();
            }
            let row: Vec<Option<String>> = (0..n_cols)
                .map(|j| {
                    record.get(j).and_then(|s| {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    })
                })
                .collect();
            rows.push(row);
        }

        // Generate column names if no headers
        let col_names = if headers.is_empty() {
            (0..n_cols).map(|i| format!("col_{i}")).collect()
        } else {
            headers
        };

        // Transpose to column-major
        let mut columns: Vec<Vec<Option<String>>> = vec![Vec::with_capacity(rows.len()); n_cols];
        for row in &rows {
            for (j, val) in row.iter().enumerate() {
                if j < n_cols {
                    columns[j].push(val.clone());
                }
            }
        }

        Ok((col_names, columns))
    }

    /// Convert raw string columns into typed [`ColumnData`] using a schema.
    ///
    /// This is also used by the JSON loader to convert parsed string data
    /// into the appropriate typed columns.
    pub fn typed_columns_from_raw(
        raw_cols: &[Vec<Option<String>>],
        schema: &DatasetSchema,
    ) -> Vec<ColumnData> {
        raw_cols
            .iter()
            .zip(schema.columns.iter())
            .map(|(col, def)| {
                use crate::data::dataset::ColumnType;
                match def.column_type {
                    ColumnType::Float64 => ColumnData::Float64(
                        col.iter()
                            .map(|v| v.as_deref().and_then(|s| s.parse::<f64>().ok()))
                            .collect(),
                    ),
                    ColumnType::Int64 => ColumnData::Int64(
                        col.iter()
                            .map(|v| v.as_deref().and_then(|s| s.parse::<i64>().ok()))
                            .collect(),
                    ),
                    ColumnType::Bool => ColumnData::Bool(
                        col.iter()
                            .map(|v| {
                                v.as_deref().and_then(|s| match s.to_lowercase().as_str() {
                                    "true" | "1" | "yes" => Some(true),
                                    "false" | "0" | "no" => Some(false),
                                    _ => None,
                                })
                            })
                            .collect(),
                    ),
                    _ => ColumnData::Str(col.clone()),
                }
            })
            .collect()
    }
}

impl DataLoader for CsvLoader {
    fn load(&self, source: &DataSource) -> Result<DatasetHandle, ModelError> {
        let path = match source {
            DataSource::File {
                path,
                format: FileFormat::Csv,
            } => path.clone(),
            DataSource::File { path, .. } => path.clone(),
            _ => {
                return Err(ModelError::InvalidInput(
                    "CsvLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path).map_err(|e| ModelError::Io(e))?;

        let (col_names, raw_cols) = self.read_all(file, None)?;
        let row_count = raw_cols.first().map_or(0, |c| c.len());

        // Build string column data for schema inference
        let str_columns: Vec<ColumnData> = raw_cols
            .iter()
            .map(|col| ColumnData::Str(col.clone()))
            .collect();

        let batch = DataBatch {
            columns: str_columns,
            row_count,
        };

        let mut schema = infer_schema(&batch, &col_names);
        // Patch column names from headers
        for (i, def) in schema.columns.iter_mut().enumerate() {
            if i < col_names.len() {
                def.name = col_names[i].clone();
            }
        }

        let typed_data = Self::typed_columns_from_raw(&raw_cols, &schema);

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
                format: FileFormat::Csv,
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
            DataSource::File {
                path,
                format: FileFormat::Csv,
            } => path.clone(),
            DataSource::File { path, .. } => path.clone(),
            _ => {
                return Err(ModelError::InvalidInput(
                    "CsvLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path)?;
        let delimiter = self.delimiter;
        let has_headers = self.has_headers;

        let mut csv_reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(has_headers)
            .flexible(true)
            .from_reader(file);

        // Consume headers
        let n_cols = if has_headers {
            csv_reader
                .headers()
                .map_err(|e| ModelError::InvalidInput(format!("CSV header error: {e}")))?
                .len()
        } else {
            0
        };

        struct CsvBatchIter {
            reader: csv::Reader<std::fs::File>,
            batch_size: usize,
            n_cols: usize,
            done: bool,
        }

        impl Iterator for CsvBatchIter {
            type Item = Result<DataBatch, ModelError>;

            fn next(&mut self) -> Option<Self::Item> {
                if self.done {
                    return None;
                }

                let mut rows: Vec<Vec<Option<String>>> = Vec::new();
                let mut local_n_cols = self.n_cols;

                for _ in 0..self.batch_size {
                    let mut record = csv::StringRecord::new();
                    match self.reader.read_record(&mut record) {
                        Ok(true) => {
                            if local_n_cols == 0 {
                                local_n_cols = record.len();
                            }
                            let row: Vec<Option<String>> = (0..local_n_cols)
                                .map(|j| {
                                    record.get(j).and_then(|s| {
                                        let t = s.trim();
                                        if t.is_empty() {
                                            None
                                        } else {
                                            Some(t.to_string())
                                        }
                                    })
                                })
                                .collect();
                            rows.push(row);
                        }
                        Ok(false) => {
                            self.done = true;
                            break;
                        }
                        Err(e) => {
                            return Some(Err(ModelError::InvalidInput(format!(
                                "CSV streaming error: {e}"
                            ))));
                        }
                    }
                }

                if rows.is_empty() {
                    return None;
                }

                self.n_cols = local_n_cols;
                let row_count = rows.len();
                let mut columns: Vec<ColumnData> = vec![];
                for j in 0..local_n_cols {
                    let col: Vec<Option<String>> =
                        rows.iter().map(|r| r.get(j).cloned().flatten()).collect();
                    columns.push(ColumnData::Str(col));
                }

                Some(Ok(DataBatch { columns, row_count }))
            }
        }

        Ok(Box::new(CsvBatchIter {
            reader: csv_reader,
            batch_size,
            n_cols,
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
                    "CsvLoader requires a File source".into(),
                ))
            }
        };

        let file = std::fs::File::open(&path)?;
        let (col_names, raw_cols) = self.read_all(file, Some(sample_size))?;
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

    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn write_temp_csv(content: &str) -> String {
        let dir = std::env::temp_dir();
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = dir.join(format!("test_csv_{}_{}.csv", std::process::id(), id));
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        path.to_string_lossy().to_string()
    }

    #[test]
    fn test_csv_load_basic() {
        let csv_data = "name,age,score\nAlice,30,95.5\nBob,25,87.3\nCharlie,35,92.1\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 3);
        assert_eq!(handle.schema.columns.len(), 3);
        assert_eq!(handle.schema.columns[0].name, "name");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_csv_load_no_headers() {
        let csv_data = "Alice,30,95.5\nBob,25,87.3\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new().with_headers(false);
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 2);
        assert!(handle.schema.columns[0].name.starts_with("col_"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_csv_load_with_delimiter() {
        let csv_data = "name\tage\tscore\nAlice\t30\t95.5\nBob\t25\t87.3\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new().with_delimiter(b'\t');
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 2);
        assert_eq!(handle.schema.columns.len(), 3);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_csv_streaming() {
        let csv_data = "a,b\n1,2\n3,4\n5,6\n7,8\n9,10\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let batches: Vec<_> = loader.load_streaming(&source, 2).unwrap().collect();
        assert!(batches.len() >= 2);
        let total_rows: usize = batches.iter().map(|b| b.as_ref().unwrap().row_count).sum();
        assert_eq!(total_rows, 5);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_csv_infer_schema() {
        let csv_data = "x,y,label\n1.0,2.0,cat\n3.0,4.0,dog\n5.0,6.0,cat\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let schema = DataLoader::infer_schema(&loader, &source, 100).unwrap();
        assert_eq!(schema.columns.len(), 3);
        assert_eq!(
            schema.columns[0].column_type,
            crate::data::ColumnType::Float64
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn test_csv_with_missing_values() {
        let csv_data = "a,b,c\n1,,hello\n,5,\n3,6,world\n";
        let path = write_temp_csv(csv_data);
        let loader = CsvLoader::new();
        let source = DataSource::File {
            path: path.clone(),
            format: FileFormat::Csv,
        };
        let handle = loader.load(&source).unwrap();
        assert_eq!(handle.row_count, 3);
        // Columns with missing values should be nullable
        let has_nullable = handle.schema.columns.iter().any(|c| c.nullable);
        assert!(has_nullable);
        std::fs::remove_file(&path).ok();
    }
}
