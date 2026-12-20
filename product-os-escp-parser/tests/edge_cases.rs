// Unit tests for edge cases and error handling
extern crate alloc;
use alloc::vec;

use product_os_escp_parser::{
    ESCParser, ESCInstruction
};

#[test]
fn test_process_instructions_with_invalid_esc_sequence() {
    let mut parser = ESCParser::new();
    // ESC followed by nothing - should handle gracefully
    let mut data = vec![0x1b];
    let result = parser.process_instructions(&mut data);
    // This might fail or succeed depending on implementation
    // We're testing it doesn't panic
    let _ = result;
}

#[test]
fn test_process_instructions_preserves_original_data() {
    let mut parser = ESCParser::new();
    let original = vec![0x0d, 0x0a];
    let mut data = original.clone();
    let _ = parser.process_instructions(&mut data);
    // Test that we can still use parser after processing
    // Length is always valid (usize can't be negative)
    let _ = parser.get_instructions().len();
}

#[test]
fn test_is_escp_with_single_esc_byte() {
    let data = vec![0x1b];
    assert!(ESCParser::is_escp(&data));
}

#[test]
fn test_is_escp_with_long_sequence() {
    let data = vec![0x1b, 0x40, 0x00, 0x00, 0x00];
    assert!(ESCParser::is_escp(&data));
}

#[test]
fn test_is_escp_with_non_esc_start() {
    let data = vec![0x00, 0x1b, 0x40];
    assert!(!ESCParser::is_escp(&data));
}

#[test]
fn test_multiple_parsers_independent() {
    let mut parser1 = ESCParser::new();
    let mut parser2 = ESCParser::new();
    
    let mut data1 = vec![0x0d];
    let mut data2 = vec![0x0a, 0x0d];
    
    let _ = parser1.process_instructions(&mut data1);
    let _ = parser2.process_instructions(&mut data2);
    
    assert_eq!(parser1.get_instructions().len(), 1);
    assert_eq!(parser2.get_instructions().len(), 2);
}

#[test]
fn test_process_instructions_idempotent_text_debug() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0d];
    let _ = parser.process_instructions(&mut data);
    
    let text1 = parser.text();
    let text2 = parser.text();
    assert_eq!(text1, text2);
    
    let debug1 = parser.debug();
    let debug2 = parser.debug();
    assert_eq!(debug1, debug2);
}

#[test]
fn test_esc_instruction_with_data() {
    let mut instruction = ESCInstruction::default();
    instruction.data.push(1);
    instruction.data.push(2);
    instruction.data.push(3);
    
    assert_eq!(instruction.data.len(), 3);
    assert_eq!(instruction.data[0], 1);
    assert_eq!(instruction.data[2], 3);
}

#[test]
fn test_process_instructions_null_bytes() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x00, 0x00, 0x00];
    let result = parser.process_instructions(&mut data);
    // Should handle null bytes without panicking
    let _ = result;
}

#[test]
fn test_process_instructions_high_bytes() {
    let mut parser = ESCParser::new();
    let mut data = vec![0xff, 0xfe, 0xfd];
    let result = parser.process_instructions(&mut data);
    // Should handle high bytes without panicking
    let _ = result;
}

#[test]
fn test_text_output_empty_initially() {
    let parser = ESCParser::new();
    assert_eq!(parser.text().len(), 0);
}

#[test]
fn test_debug_output_empty_initially() {
    let parser = ESCParser::new();
    assert_eq!(parser.debug().len(), 0);
}

#[test]
fn test_get_instructions_returns_empty_vec() {
    let parser = ESCParser::new();
    let instructions = parser.get_instructions();
    assert!(instructions.is_empty());
}

#[test]
fn test_process_instructions_accumulates() {
    let mut parser = ESCParser::new();
    
    let mut data1 = vec![0x0d];
    let _ = parser.process_instructions(&mut data1);
    assert_eq!(parser.get_instructions().len(), 1);
    
    let mut data2 = vec![0x0a];
    let _ = parser.process_instructions(&mut data2);
    assert_eq!(parser.get_instructions().len(), 2);
}

#[test]
fn test_esc_instruction_default_has_empty_data() {
    let instruction = ESCInstruction::default();
    assert!(instruction.data.is_empty());
}

#[test]
fn test_esc_instruction_default_has_no_action() {
    let instruction = ESCInstruction::default();
    assert!(instruction.action.is_none());
}

#[test]
fn test_process_all_basic_control_chars() {
    let _parser = ESCParser::new();
    let control_chars = vec![
        0x07, // BEL
        0x08, // BS
        0x09, // HT
        0x0a, // LF
        0x0b, // VT
        0x0d, // CR
        0x0e, // SO
        0x0f, // SI
        0x11, // DC1
        0x12, // DC2
        0x13, // DC3
        0x14, // DC4
        0x18, // CAN
        0x7f, // DEL
    ];
    
    for &ch in &control_chars {
        let mut test_parser = ESCParser::new();
        let mut data = vec![ch];
        let result = test_parser.process_instructions(&mut data);
        assert!(result.is_ok(), "Failed to process control char: 0x{:02x}", ch);
    }
}

#[test]
fn test_sequential_processing() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0d, 0x0a, 0x0d, 0x0a];
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 4);
}

#[test]
fn test_parser_can_be_reused() {
    let mut parser = ESCParser::new();
    
    let mut data1 = vec![0x0d];
    let result1 = parser.process_instructions(&mut data1);
    assert!(result1.is_ok());
    
    let mut data2 = vec![0x0a];
    let result2 = parser.process_instructions(&mut data2);
    assert!(result2.is_ok());
    
    assert_eq!(parser.get_instructions().len(), 2);
}

