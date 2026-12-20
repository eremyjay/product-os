// Integration tests for product-os-escp-parser public API
// These tests ensure that the public API remains stable and functional

extern crate alloc;
use alloc::vec;

use product_os_escp_parser::{
    ESCParser, ESCInstruction, ESCParserError, ESCMode, CharacterSetting, 
    CharacterMode, ESCColor, ESCDefineGraphicsData
};

#[test]
fn test_esc_parser_new() {
    let parser = ESCParser::new();
    assert_eq!(parser.get_instructions().len(), 0);
}

#[test]
fn test_esc_parser_is_escp_with_esc_prefix() {
    let data = vec![0x1b, 0x40]; // ESC @
    assert!(ESCParser::is_escp(&data));
}

#[test]
fn test_esc_parser_is_escp_without_esc_prefix() {
    let data = vec![0x41, 0x42]; // AB
    assert!(!ESCParser::is_escp(&data));
}

#[test]
fn test_esc_parser_is_escp_empty_data() {
    let data = vec![];
    assert!(!ESCParser::is_escp(&data));
}

#[test]
fn test_esc_parser_text_empty() {
    let parser = ESCParser::new();
    assert_eq!(parser.text(), "");
}

#[test]
fn test_esc_parser_debug_empty() {
    let parser = ESCParser::new();
    assert_eq!(parser.debug(), "");
}

#[test]
fn test_esc_parser_get_instructions() {
    let parser = ESCParser::new();
    let instructions = parser.get_instructions();
    assert!(instructions.is_empty());
}

#[test]
fn test_esc_instruction_default() {
    let instruction = ESCInstruction::default();
    assert_eq!(instruction.prefix, 0);
    assert_eq!(instruction.instruction_primary, 0);
    assert_eq!(instruction.instruction_secondary, 0);
    assert_eq!(instruction.data.len(), 0);
    assert!(instruction.action.is_none());
}

#[test]
fn test_esc_mode_equality() {
    assert_eq!(ESCMode::EscPos, ESCMode::EscPos);
    assert_eq!(ESCMode::EscP, ESCMode::EscP);
    assert_eq!(ESCMode::EscP2, ESCMode::EscP2);
    assert_eq!(ESCMode::EscP9Pin, ESCMode::EscP9Pin);
    assert_ne!(ESCMode::EscPos, ESCMode::EscP);
}

#[test]
fn test_character_setting_equality() {
    assert_eq!(CharacterSetting::Normal, CharacterSetting::Normal);
    assert_eq!(CharacterSetting::SuperSubScript, CharacterSetting::SuperSubScript);
    assert_ne!(CharacterSetting::Normal, CharacterSetting::SuperSubScript);
}

#[test]
fn test_character_mode_equality() {
    assert_eq!(CharacterMode::Draft, CharacterMode::Draft);
    assert_eq!(CharacterMode::LQ, CharacterMode::LQ);
    assert_ne!(CharacterMode::Draft, CharacterMode::LQ);
}

#[test]
fn test_esc_color_all_variants() {
    // Test that all color variants can be created
    let _colors = [ESCColor::Black,
        ESCColor::Magenta,
        ESCColor::Cyan,
        ESCColor::Violet,
        ESCColor::Yellow,
        ESCColor::Red,
        ESCColor::Green];
}

#[test]
fn test_esc_color_equality() {
    assert_eq!(ESCColor::Black, ESCColor::Black);
    assert_eq!(ESCColor::Red, ESCColor::Red);
    assert_ne!(ESCColor::Black, ESCColor::Red);
}

#[test]
fn test_esc_parser_error_debug() {
    let error = ESCParserError::InvalidESCInstruction;
    let debug_str = format!("{:?}", error);
    assert!(debug_str.contains("InvalidESCInstruction"));
}

#[test]
fn test_esc_define_graphics_data_new_extended() {
    // After reverse, pop() gets [1,2,3,4] then [48,65,...]
    let mut data = vec![1, 2, 3, 4, 48, 65, 0, 0, 0, 0];
    let gfx = ESCDefineGraphicsData::new(&mut data, true, false);
    assert_eq!(gfx.p1, 1);
    assert_eq!(gfx.p2, 2);
    assert_eq!(gfx.p3, 3);
    assert_eq!(gfx.p4, 4);
    assert_eq!(gfx.m, 48);
    assert_eq!(gfx.f, 65);
}

#[test]
fn test_esc_define_graphics_data_new_basic() {
    let mut data = vec![48, 65];
    let gfx = ESCDefineGraphicsData::new(&mut data, false, true);
    assert_eq!(gfx.p1, 0);
    assert_eq!(gfx.p2, 0);
    assert_eq!(gfx.p3, 0);
    assert_eq!(gfx.p4, 0);
    assert_eq!(gfx.m, 48);
    assert_eq!(gfx.f, 65);
}

#[test]
fn test_esc_define_graphics_data_new_normal() {
    // After reverse, pop() gets [1,2] then [48,65]
    let mut data = vec![1, 2, 48, 65];
    let gfx = ESCDefineGraphicsData::new(&mut data, false, false);
    assert_eq!(gfx.p1, 1);
    assert_eq!(gfx.p2, 2);
    assert_eq!(gfx.p3, 0);
    assert_eq!(gfx.p4, 0);
    assert_eq!(gfx.m, 48);
    assert_eq!(gfx.f, 65);
}

// Test process_instructions with simple data
#[test]
fn test_process_instructions_empty() {
    let mut parser = ESCParser::new();
    let mut data = vec![];
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
}

// Test process_instructions with carriage return (0x0D)
#[test]
fn test_process_instructions_carriage_return() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0d]; // CR
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with line feed (0x0A)
#[test]
fn test_process_instructions_line_feed() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0a]; // LF
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with form feed (0x0C)
#[test]
fn test_process_instructions_form_feed() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0c]; // FF
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with horizontal tab (0x09)
#[test]
fn test_process_instructions_horizontal_tab() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x09]; // HT
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with vertical tab (0x0B)
#[test]
fn test_process_instructions_vertical_tab() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0b]; // VT
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with backspace (0x08)
#[test]
fn test_process_instructions_backspace() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x08]; // BS
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with beeper (0x07)
#[test]
fn test_process_instructions_beeper() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x07]; // BEL
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with cancel line (0x18)
#[test]
fn test_process_instructions_cancel_line() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x18]; // CAN
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with select printer (0x11)
#[test]
fn test_process_instructions_select_printer() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x11]; // DC1
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with deselect printer (0x13)
#[test]
fn test_process_instructions_deselect_printer() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x13]; // DC3
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with select condensed printing (0x0F)
#[test]
fn test_process_instructions_select_condensed() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0f]; // SI
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with cancel condensed printing (0x12)
#[test]
fn test_process_instructions_cancel_condensed() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x12]; // DC2
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with select double width (0x0E)
#[test]
fn test_process_instructions_select_double_width() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0e]; // SO
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with cancel double width (0x14)
#[test]
fn test_process_instructions_cancel_double_width() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x14]; // DC4
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with delete last character (0x7F)
#[test]
fn test_process_instructions_delete_last_char() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x7f]; // DEL
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test process_instructions with multiple instructions
#[test]
fn test_process_instructions_multiple() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0d, 0x0a]; // CR + LF
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 2);
}

// Test process_instructions with ESC @ (initialize printer)
#[test]
fn test_process_instructions_esc_initialize() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x1b, 0x40]; // ESC @
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
    assert_eq!(parser.get_instructions().len(), 1);
}

// Test that ESCAction trait methods exist and work with trait objects
#[test]
fn test_esc_action_trait_object() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x0d]; // CR
    let _ = parser.process_instructions(&mut data);
    
    if let Some(instruction) = parser.get_instructions().first() {
        if let Some(action) = &instruction.action {
            // Test trait methods are callable
            let _data = action.get_data();
            let _debug = action.debug();
            let _text = action.text();
        }
    }
}

// Test ESCInstruction can be created manually
#[test]
fn test_esc_instruction_manual_creation() {
    let instruction = ESCInstruction {
        prefix: 0x1b,
        instruction_primary: 0x40,
        instruction_secondary: 0,
        data: vec![1, 2, 3],
        action: None,
    };
    
    assert_eq!(instruction.prefix, 0x1b);
    assert_eq!(instruction.instruction_primary, 0x40);
    assert_eq!(instruction.data, vec![1, 2, 3]);
}

// Test that parser can handle text printing data
#[test]
fn test_process_instructions_print_text() {
    let mut parser = ESCParser::new();
    let mut data = vec![0x48, 0x65, 0x6c, 0x6c, 0x6f]; // "Hello"
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
}

// Test combining ESC sequences with text
#[test]
fn test_process_instructions_mixed_content() {
    let mut parser = ESCParser::new();
    let mut data = vec![
        0x1b, 0x40, // ESC @ (initialize)
        0x48, 0x69, // "Hi"
        0x0d, 0x0a, // CR LF
    ];
    let result = parser.process_instructions(&mut data);
    assert!(result.is_ok());
}

