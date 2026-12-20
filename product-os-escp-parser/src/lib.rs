#![no_std]
#![warn(missing_docs)]
#![warn(clippy::all)]
#![allow(clippy::match_like_matches_macro)]
#![allow(clippy::collapsible_match)] // Nested matches are more readable in parser code
#![allow(clippy::ptr_arg)] // &mut Vec is part of the public API
#![allow(dead_code)]
//! # Product OS: ESC/P Parser
//!
//! Parser for ESC/P, ESC/P2, ESC/POS, and 9-pin printer protocols.
//!
//! The parser converts raw printer data into structured instructions.
//!
//! ## Features
//!
//! - Support for ESC/P, ESC/P2, ESC/POS, and 9-pin protocols
//! - `no_std` compatible with `alloc`
//! - Instruction parsing
//! - Graphics data handling
//!
//! ## Example
//!
//! ```rust
//! use product_os_escp_parser::ESCParser;
//!
//! let mut parser = ESCParser::new();
//! let mut data = vec![0x1b, 0x40]; // ESC @ (Initialize printer)
//! parser.process_instructions(&mut data).unwrap();
//!
//! println!("Parsed {} instructions", parser.get_instructions().len());
//! ```
//!
//! ## Protocol References
//!
//! - [ESC/POS Command Reference](https://aures-support.com/DATA/drivers/Imprimantes/Commande%20ESCPOS.pdf)
//! - [ESC/P Reference](https://support2.epson.net/manuals/english/page/epl_n4000plus/ref_g/APCOM_3.HTM)
//! - [ESC/P2 Reference](https://files.support.epson.com/pdf/general/escp2ref.pdf)

extern crate alloc;

use downcast_rs::{impl_downcast, Downcast};

use alloc::boxed::Box;
use alloc::string::String;
use alloc::{format, vec};
use alloc::vec::Vec;
use core::fmt::Debug;


/// An ESC/P instruction with associated data and action
///
/// Represents a single parsed instruction from an ESC/P data stream.
/// Each instruction consists of a prefix byte, primary and secondary instruction bytes,
/// associated data, and an optional action to be performed.
#[derive(Debug)]
#[derive(Default)]
pub struct ESCInstruction {
    /// The prefix byte of the instruction (e.g., ESC, GS, FS)
    pub prefix: u8,
    /// The primary instruction byte following the prefix
    pub instruction_primary: u8,
    /// The secondary instruction byte (if applicable)
    pub instruction_secondary: u8,
    /// Additional data bytes associated with this instruction
    pub data: Vec<u8>,
    /// The action to be performed for this instruction
    pub action: Option<Box<dyn ESCAction>>
}



/// Trait for actions that can be performed by ESC/P instructions
///
/// This trait defines the interface for instruction actions. Each action can provide
/// its data, debug representation, and text output.
///
/// # Note
///
/// This trait uses `downcast-rs` for dynamic typing support, allowing downcasting of trait objects.
pub trait ESCAction: Debug + Downcast {
    /// Get the raw data bytes associated with this action
    fn get_data(&self) -> Vec<u8>;
    
    /// Get a debug string representation of this action
    ///
    /// Returns a human-readable description suitable for debugging.
    fn debug(&self) -> String;
    
    /// Get the text representation of this action
    ///
    /// For actions that produce text output, this returns that text.
    /// For other actions, this may return an empty string.
    fn text(&self) -> &str;
}

impl_downcast!(ESCAction);

/// Errors that can occur during ESC/P parsing
#[derive(Debug)]
pub enum ESCParserError {
    /// An invalid or unrecognized ESC/P instruction was encountered
    InvalidESCInstruction
}

/// ESC/P protocol mode
///
/// Specifies which variant of the ESC/P protocol is being used.
/// Different modes support different command sets and behaviors.
#[derive(Debug, PartialEq, Eq)]
pub enum ESCMode {
    /// ESC/POS mode - commonly used in POS receipt printers
    EscPos,
    /// ESC/P mode - standard Epson printer protocol
    EscP,
    /// ESC/P2 mode - extended Epson protocol with additional features
    EscP2,
    /// ESC/P 9-pin mode - for 9-pin dot matrix printers
    EscP9Pin
}

/// Character setting mode
///
/// Specifies how characters should be rendered.
#[derive(Debug, PartialEq, Eq)]
pub enum CharacterSetting {
    /// Normal character rendering
    Normal,
    /// Superscript or subscript mode
    SuperSubScript
}

/// Character quality mode
///
/// Specifies the print quality for characters.
#[derive(Debug, PartialEq, Eq)]
pub enum CharacterMode {
    /// Draft quality (faster, lower quality)
    Draft,
    /// Letter Quality (slower, higher quality)
    LQ
}

/// Available printing colors
///
/// Represents the colors available for printing on color-capable printers.
#[derive(Debug, PartialEq, Eq)]
pub enum ESCColor {
    /// Black
    Black,
    /// Magenta
    Magenta,
    /// Cyan
    Cyan,
    /// Violet
    Violet,
    /// Yellow
    Yellow,
    /// Red
    Red,
    /// Green
    Green
}

/// ESC/P Parser
///
/// The main parser for processing ESC/P printer data streams.
///
/// This parser maintains state about the current parsing mode, character settings,
/// and accumulates parsed instructions. It can handle various ESC/P protocol variants
/// including ESC/POS, ESC/P, ESC/P2, and 9-pin modes.
///
/// # Examples
///
/// ```rust
/// use product_os_escp_parser::ESCParser;
///
/// let mut parser = ESCParser::new();
/// let mut data = vec![0x0d, 0x0a]; // CR LF
/// parser.process_instructions(&mut data).unwrap();
///
/// assert_eq!(parser.get_instructions().len(), 2);
/// ```
#[derive(Debug)]
pub struct ESCParser {
    parser_mode: ESCMode,
    instructions: Vec<ESCInstruction>,
    character_setting: CharacterSetting,
    character_mode: CharacterMode,
    image_mode: bool,
    set_most_significant_bit_to_zero: bool,
    set_most_significant_bit_to_one: bool,
}

impl Default for ESCParser {
    fn default() -> Self {
        Self {
            parser_mode: ESCMode::EscPos,
            instructions: Vec::new(),
            character_setting: CharacterSetting::Normal,
            character_mode: CharacterMode::LQ,
            image_mode: false,
            set_most_significant_bit_to_zero: false,
            set_most_significant_bit_to_one: false,
        }
    }
}

#[allow(missing_docs)] // Internal implementation methods
impl ESCParser {
    /// Creates a new ESC/P parser with default settings
    ///
    /// The parser starts in ESC/POS mode with LQ (Letter Quality) character mode.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_escp_parser::ESCParser;
    ///
    /// let parser = ESCParser::new();
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Check if data starts with an ESC byte
    ///
    /// This is a utility method to quickly determine if a byte stream
    /// begins with an ESC/P instruction (0x1B).
    ///
    /// # Arguments
    ///
    /// * `data` - The byte slice to check
    ///
    /// # Returns
    ///
    /// Returns `true` if the first byte is 0x1B (ESC), `false` otherwise.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_escp_parser::ESCParser;
    ///
    /// let esc_data = vec![0x1b, 0x40];
    /// assert!(ESCParser::is_escp(&esc_data));
    ///
    /// let plain_data = vec![0x41, 0x42];
    /// assert!(!ESCParser::is_escp(&plain_data));
    /// ```
    pub fn is_escp(data: &[u8]) -> bool {
        data.first().map_or(false, |&c| c == 0x1b)
    }

    /// Extract text content from all parsed instructions
    ///
    /// Iterates through all instructions and concatenates their text output.
    /// Only instructions with actions that produce text will contribute to the result.
    ///
    /// # Returns
    ///
    /// A `String` containing all text content from the instructions.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_escp_parser::ESCParser;
    ///
    /// let mut parser = ESCParser::new();
    /// // ... process some instructions ...
    /// let text = parser.text();
    /// ```
    pub fn text(&self) -> String {
        let mut output = String::new();

        for instruction in &self.instructions {
            match &instruction.action {
                None => {}
                Some(action) => {
                    output.push_str(action.text());
                }
            }
        }

        output
    }

    /// Get debug information from all parsed instructions
    ///
    /// Similar to `text()`, but returns debug-formatted output from all instructions.
    ///
    /// # Returns
    ///
    /// A `String` containing debug information from all instructions.
    pub fn debug(&self) -> String {
        let mut output = String::new();

        for instruction in &self.instructions {
            match &instruction.action {
                None => {}
                Some(action) => {
                    output.push_str(action.debug().as_str());
                }
            }
        }

        output
    }

    /// Get a reference to all parsed instructions
    ///
    /// Returns a slice of all instructions that have been successfully parsed
    /// by this parser instance.
    ///
    /// # Returns
    ///
    /// A reference to the vector of parsed instructions.
    pub fn get_instructions(&self) -> &Vec<ESCInstruction> {
        &self.instructions
    }

    /// Process ESC/P instructions from raw byte data
    ///
    /// Parses a sequence of bytes as ESC/P instructions and adds them to the parser's
    /// instruction list. The parser maintains state across multiple calls, accumulating
    /// instructions.
    ///
    /// # Arguments
    ///
    /// * `data` - A mutable reference to the byte vector to parse
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` if all instructions were parsed successfully, or
    /// `Err(ESCParserError::InvalidESCInstruction)` if an invalid instruction is encountered.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_escp_parser::ESCParser;
    ///
    /// let mut parser = ESCParser::new();
    /// let mut data = vec![0x1b, 0x40]; // ESC @ (Initialize)
    ///
    /// match parser.process_instructions(&mut data) {
    ///     Ok(_) => println!("Parsed successfully"),
    ///     Err(e) => eprintln!("Parse error: {:?}", e),
    /// }
    /// ```
    pub fn process_instructions(&mut self, data: &mut Vec<u8>) -> Result<(), ESCParserError> {
        let data = &mut data.clone();
        data.reverse();

        loop {
            let instruction = match data.pop() {
                None => break,
                Some(char) => {
                    match char {
                        0x1b => { // 27, ESC
                            self.process_esc_instruction(data)?
                        }
                        0x0d => { // 13, CR
                            self.carriage_return(data)?
                        }
                        0x0a => { // 10, LF
                            self.line_feed(data)?
                        }
                        0x0c => { // 12, FF
                            match self.parser_mode {
                                ESCMode::EscPos => {
                                    self.print_data_in_page_mode(data)?
                                }
                                _ => {
                                    self.form_feed(data)?
                                }
                            }
                        }
                        0x09 => { // 9, HT
                            self.tab_horizontally(data)?
                        }
                        0x0b => { // 11, VT
                            self.tab_vertically(data)?
                        }
                        0x08 => { // 8, BS
                            self.backspace(data)?
                        }
                        0x0f => { // 15, SI
                            self.select_condensed_printing_no_esc(data)?
                        }
                        0x10 => { // 16, DLE
                            self.process_dle_instruction(data)?
                        }
                        0x12 => { // 18, DC2
                            self.cancel_condensed_printing(data)?
                        }
                        0x0e => { // 14, SO
                            self.select_double_width_printing_one_line_no_esc(data)?
                        }
                        0x14 => { // 20, DC4
                            self.cancel_double_width_printing_one_line(data)?
                        }
                        0x07 => { // 7, BEL
                            self.beeper(data)?
                        }
                        0x18 => { // 24, CAN
                            self.cancel_line(data)?
                        }
                        0x7f => { // 127, DEL
                            self.delete_last_character_in_buffer(data)?
                        }
                        0x11 => { // 17, DC1
                            self.select_printer(data)?
                        }
                        0x13 => { // 19, DC3
                            self.deselect_printer(data)?
                        }
                        0x1c => { // 28, FS
                            self.process_fs_instruction(data)?
                        }
                        0x1d => { // 29, GS
                            self.process_gs_instruction(data)?
                        }
                        _ => {
                            data.insert(0, char);

                            if self.image_mode {
                                self.binary_mode_commands(data)?
                            }
                            else {
                                self.print_data(data)?
                            }
                        }
                    }
                }
            };

            self.instructions.push(instruction);
        }

        Ok(())
    }

    pub fn process_esc_instruction(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut instruction = ESCInstruction {
            prefix: 0x1b,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: None
        };

        let _res = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                instruction.instruction_primary = char;
                let ins = &mut instruction;

                match char {
                    0x28 => { // 40, (
                        self.open_parentheses_instruction(data, ins)
                    }
                    0x43 => { // 67, C
                        self.set_page_length_in_lines_or_inches(data, ins)
                    }
                    0x4e => { // 78, N
                        self.set_bottom_margin(data, ins)
                    }
                    0x4f => { // 79, O
                        self.cancel_bottom_margin(data, ins)
                    }
                    0x51 => { // 81, Q
                        self.set_right_margin(data, ins)
                    }
                    0x6c => { // 108, l
                        self.set_right_margin(data, ins)
                    }
                    0x24 => { // 36, $
                        self.set_absolute_horizontal_print_position(data, ins)
                    }
                    0x5c => { // 92, \
                        self.set_relative_horizontal_print_position(data, ins)
                    }
                    0x4a => { // 74, J
                        match self.parser_mode {
                            ESCMode::EscPos => self.print_and_feed_paper(data, ins),
                            _ => self.advance_print_position_vertically(data, ins)
                        }
                    }
                    0x66 => { // 102, f
                        self.horizontal_or_vertical_skip(data, ins)
                    }
                    0x30 => { // 48, 0
                        self.select_1_8_inch_line_spacing(data, ins)
                    }
                    0x32 => { // 50, 2
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_default_line_spacing(data, ins),
                            _ => self.select_1_6_inch_line_spacing(data, ins)
                        }
                    }
                    0x33 => { // 51, 3
                        match self.parser_mode {
                            ESCMode::EscPos => self.set_line_spacing(data, ins),
                            _ => self.set_n_180_or_216_inch_line_spacing(data, ins)
                        }
                    }
                    0x2b => { // 43, +
                        self.set_n_360_inch_line_spacing(data, ins)
                    }
                    0x41 => { // 65, A
                        self.set_n_60_or_72_inch_line_spacing(data, ins)
                    }
                    0x31 => { // 49, 1
                        self.select_7_72_inch_line_spacing(data, ins)
                    }
                    0x44 => { // 68, D
                        self.set_horizontal_tabs(data, ins)
                    }
                    0x42 => { // 66, B
                        self.set_vertical_tabs(data, ins)
                    }
                    0x62 => { // 98, b
                        self.set_vertical_tabs_in_vfu_channels(data, ins)
                    }
                    0x2f => { // 47, /
                        self.select_vertical_tab_channel(data, ins)
                    }
                    0x65 => { // 101, e
                        self.set_fixed_tab_increment(data, ins)
                    }
                    0x61 => { // 97, a
                        self.select_justification(data, ins)
                    }
                    0x74 => { // 116, t
                        self.select_character_table(data, ins)
                    }
                    0x52 => { // 82, R
                        self.select_an_international_character_set(data, ins)
                    }
                    0x26 => { // 38, &
                        self.define_user_defined_characters(data, ins)
                    }
                    0x3a => { // 58, :
                        self.copy_rom_to_ram(data, ins)
                    }
                    0x25 => { // 37, %
                        self.select_user_defined_set(data, ins)
                    }
                    0x78 => { // 120, x
                        self.select_lq_or_draft(data, ins)
                    }
                    0x6b => { // 107, k
                        self.select_typeface(data, ins)
                    }
                    0x58 => { // 88, X
                        self.select_font_by_pitch_and_point(data, ins)
                    }
                    0x63 => { // 99, c
                        match self.parser_mode {
                            ESCMode::EscPos => self.c_instruction(data, ins),
                            _ => self.set_horizontal_motion_index(data, ins)
                        }
                    }
                    0x50 => { // 80, P
                        self.select_10_5_point_10_cpi(data, ins)
                    }
                    0x4d => { // 77, M
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_character_font(data, ins),
                            _ => self.select_10_5_point_12_cpi(data, ins)
                        }
                    }
                    0x67 => { // 103, g
                        self.select_10_5_point_15_cpi(data, ins)
                    }
                    0x70 => { // 112, p
                        match self.parser_mode {
                            ESCMode::EscPos => self.generate_pulse(data, ins),
                            _ => self.turn_proportional_mode_on_off(data, ins)
                        }
                    }
                    0x20 => { // 32, SP
                        match self.parser_mode {
                            ESCMode::EscPos => self.set_right_side_character_spacing(data, ins),
                            _ => self.set_intercharacter_space(data, ins)
                        }
                    }
                    0x45 => { // 69, E
                        self.select_bold_font(data, ins)
                    }
                    0x46 => { // 70, F
                        self.cancel_bold_font(data, ins)
                    }
                    0x34 => { // 52, 4
                        self.select_bold_font(data, ins)
                    }
                    0x35 => { // 53, 5
                        self.cancel_bold_font(data, ins)
                    }
                    0x21 => { // 33, !
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_print_mode(data, ins),
                            _ => self.master_select(data, ins)
                        }
                    }
                    0x47 => { // 71, G
                        self.select_double_strike_printing(data, ins)
                    }
                    0x48 => { // 72, H
                        self.cancel_double_strike_printing(data, ins)
                    }
                    0x2d => { // 45, -
                        self.turn_underline_on_off(data, ins)
                    }
                    0x53 => { // 83, S
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_standard_mode(data, ins),
                            _ => self.select_superscript_subscript_printing(data, ins)
                        }
                    }
                    0x54 => { // 84, T
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_print_direction_in_page_mode(data, ins),
                            _ => self.cancel_superscript_subscript_printing(data, ins)
                        }
                    }
                    0x71 => { // 113, q
                        self.select_character_style(data, ins)
                    }
                    0x0f => { // 15, SI
                        self.select_condensed_printing(data, ins)
                    }
                    0x0e => { // 14, SO
                        self.select_double_width_printing_one_line(data, ins)
                    }
                    0x57 => { // 87, W
                        match self.parser_mode {
                            ESCMode::EscPos => self.set_printing_area_in_page_mode(data, ins),
                            _ => self.turn_double_width_printing_on_off(data, ins)
                        }
                    }
                    0x77 => { // 119, w
                        self.turn_double_height_printing_on_off(data, ins)
                    }
                    0x36 => { // 54, 6
                        self.enable_printing_of_upper_control_codes(data, ins)
                    }
                    0x37 => { // 55, 7
                        self.enable_upper_control_codes(data, ins)
                    }
                    0x49 => { // 73, I
                        self.enable_printing_of_control_codes(data, ins)
                    }
                    0x6d => { // 109, m
                        self.select_printing_of_upper_control_codes(data, ins)
                    }
                    0x19 => { // 25, EM
                        self.control_paper_loading_ejecting(data, ins)
                    }
                    0x55 => { // 85, U
                        self.turn_unidirectional_mode_on_off(data, ins)
                    }
                    0x3c => { // 60, <
                        self.unidirectional_mode_one_line(data, ins)
                    }
                    0x38 => { // 56, 8
                        self.disable_paper_out_detector(data, ins)
                    }
                    0x39 => { // 57, 9
                        self.enable_paper_out_detector(data, ins)
                    }
                    0x73 => { // 115, s
                        self.select_low_speed_mode(data, ins)
                    }
                    0x2e => { // 46, .
                        self.print_raster_graphics_or_enter_tiff_compressed_mode(data, ins)
                    }
                    0x2a => { // 42, *
                        self.select_bit_image(data, ins)
                    }
                    0x3f => { // 63, ?
                        match self.parser_mode {
                            ESCMode::EscPos => self.cancel_user_defined_characters(data, ins),
                            _ => self.reassign_bit_image_mode(data, ins)
                        }
                    }
                    0x4b => { // 75, K
                        self.select_60_dpi_graphics(data, ins)
                    }
                    0x4c => { // 76, L
                        match self.parser_mode {
                            ESCMode::EscPos => self.select_page_mode(data, ins),
                            _ => self.select_120_dpi_graphics(data, ins)
                        }
                    }
                    0x59 => { // 89, Y
                        self.select_120_dpi_double_speed_graphics(data, ins)
                    }
                    0x5a => { // 90, Z
                        self.select_240_dpi_graphics(data, ins)
                    }
                    0x5e => { // 94, ^
                        self.select_60_120_dpi_9_pin_graphics(data, ins)
                    }
                    0x72 => { // 114, r
                        self.select_printing_color(data, ins)
                    }
                    0x40 => { // 64, @
                        self.initialize_printer(data, ins)
                    }
                    0x23 => { // 35, #
                        self.cancel_msb_control(data, ins)
                    }
                    0x3d => { // 61, =
                        match self.parser_mode {
                            ESCMode::EscPos => self.set_peripheral_device(data, ins),
                            _ => self.set_msb_to_0(data, ins)
                        }
                    }
                    0x3e => { // 62, >
                        self.set_msb_to_1(data, ins)
                    }
                    0x6a => { // 106, j
                        self.reverse_paper_feed(data, ins)
                    }
                    0x69 => { // 105, i
                        self.select_immediate_print_mode(data, ins)
                    }
                    0x56 => { // 86, V
                        self.turn_90_clockwise_rotation_mode_on_off(data, ins)
                    }
                    0x64 => { // 100, d
                        self.print_and_feed_n_lines(data, ins)
                    }
                    0x7b => { // 123, {
                        self.turn_on_off_upside_down_printing_mode(data, ins)
                    }
                    0x0c => { // 12, FF
                        self.print_buffer_data(data, ins)
                    }
                    // NOTE: 0x67 and 0x30 duplicate matches removed (unreachable)
                    // The first occurrences at lines ~443 and ~362 handle these cases
                    // TODO: implement Initialize / Transmit maintenance counter (0x67)
                    // TODO: implement Set online recovery wait time (0x30)
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        Ok(instruction)
    }

    pub fn process_dle_instruction(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut instruction = ESCInstruction {
            prefix: 0x10,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: None
        };

        let _res = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                instruction.instruction_primary = char;
                let ins = &mut instruction;

                match char {
                    0x04 => { // 04, EOT
                        self.real_time_status_transmission(data, ins)
                    }
                    0x05 => { // 05, ENQ
                        self.real_time_request_to_printer(data, ins)
                    }
                    0x14 => { // 20, DC4
                        self.real_time_generate_pulse(data, ins)
                    }
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        Ok(instruction)
    }


    pub fn process_fs_instruction(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut instruction = ESCInstruction {
            prefix: 0x1c,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: None
        };

        let _res = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                instruction.instruction_primary = char;
                let ins = &mut instruction;

                match char {
                    0x28 => { // 40, (
                        self.enable_disable_automatic_status_back_extended(data, ins)
                    }
                    0x21 => { // 33, !
                        self.print_mode_for_kanji_characters(data, ins)
                    }
                    0x26 => { // 38, &
                        self.select_kanji_character_mode(data, ins)
                    }
                    0x2d => { // 45, -
                        self.turn_underline_on_off_for_kanji_characters(data, ins)
                    }
                    0x2e => { // 46, .
                        self.cancel_kanji_character_mode(data, ins)
                    }
                    0x32 => { // 50, 2
                        self.user_defined_kanji_characters(data, ins)
                    }
                    0x3f => { // 63, ?
                        self.cancel_user_defined_kanji_characters(data, ins)
                    }
                    0x43 => { // 67, C
                        self.select_kanji_character_code_system(data, ins)
                    }
                    0x53 => { // 83, S
                        self.set_kanji_character_spacing(data, ins)
                    }
                    0x57 => { // 87, W
                        self.turn_quadruple_size_mode_on_off_for_kanji_characters(data, ins)
                        // NOTE: Removed duplicate 0x57 match for select_kanji_character_font (unreachable)
                    }
                    0x70 => { // 112, p
                        self.print_nv_download_graphics_data(true, data, ins)
                    }
                    0x71 => { // 113, q
                        data.push(9);
                        self.define_nv_download_graphics_data(false, true, data, ins)
                    }
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        Ok(instruction)
    }


    pub fn process_gs_instruction(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut instruction = ESCInstruction {
            prefix: 0x1d,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: None
        };

        let _res = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                instruction.instruction_primary = char;
                let ins = &mut instruction;

                match char {
                    0x21 => { // 33, !
                        self.select_character_size(data, ins)
                    }
                    0x24 => { // 36, $
                        self.set_absolute_vertical_print_position_in_page_mode(data, ins)
                    }
                    0x28 => { // 40, (
                        self.open_parentheses_instruction(data, ins)
                    }
                    0x2a => { // 42, *
                        data.push(10);
                        self.define_nv_download_graphics_data(false, true, data, ins)
                    }
                    0x2f => { // 47, /
                        self.print_nv_download_graphics_data(false, data, ins)
                    }
                    0x38 => { // 56, 8
                        self.eight_instruction(data, ins)
                    }
                    0x3a => { // 58, :
                        self.start_end_macro_definition(data, ins)
                    }
                    0x42 => { // 66, B
                        self.turn_white_black_reverse_printing_mode(data, ins)
                    }
                    0x44 => { // 68, D
                        self.define_windows_bmp_download_graphics_data(data, ins)
                    }
                    0x48 => { // 72, H
                        self.select_printing_position_of_hri_characters(data, ins)
                    }
                    0x4c => { // 76, L
                        self.set_left_margin_gs(data, ins)
                    }
                    0x50 => { // 80, P
                        self.set_horizontal_and_vertical_motion_units(data, ins)
                    }
                    0x51 => { // 81, Q
                        data.push(11);
                        self.define_nv_download_graphics_data(false, true, data, ins)
                    }
                    0x54 => { // 84, T
                        self.set_print_position_to_line_beginning(data, ins)
                    }
                    0x56 => { // 86, V
                        self.select_cut_mode_and_cut_paper(data, ins)
                    }
                    0x57 => { // 87, W
                        self.set_printing_area_width(data, ins)
                    }
                    0x5c => { // 92, \
                        self.set_relative_vertical_print_position_in_page_mode(data, ins)
                    }
                    0x5e => { // 94, ^
                        self.execute_macro(data, ins)
                    }
                    0x61 => { // 97, a
                        self.enable_disable_automatic_status_back(data, ins)
                    }
                    0x66 => { // 102, f
                        self.select_font_for_human_readable_interpretation_hri_characters(data, ins)
                    }
                    0x68 => { // 104, h
                        self.select_barcode_height(data, ins)
                    }
                    0x6a => { // 106, j
                        self.enable_disable_automatic_status_back_ink(data, ins)
                    }
                    0x6b => { // 107, k
                        self.print_barcode(data, ins)
                    }
                    0x72 => { // 114, r
                        self.transmit_status(data, ins)
                    }
                    0x76 => { // 118, v
                        data.push(11);
                        self.define_nv_download_graphics_data(false, true, data, ins)
                    }
                    0x77 => { // 119, w
                        self.set_barcode_width(data, ins)
                    }
                    0x49 => { // 73, I
                        self.transmit_printer_id(data, ins)
                    }
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        Ok(instruction)
    }

    pub fn binary_mode_commands(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut instruction = ESCInstruction {
            prefix: 0x00,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: None
        };

        let one = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let two = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let three = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let four = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let instruction_ref = &mut instruction;

        if one == 0x00 && two == 0x1f {
            match self.transfer_raster_graphics_data(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if one == 0x01 && two == 0x0f {
            match self.set_relative_horizontal_position(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if one == 0x01 && two == 0x1f {
            match self.set_relative_vertical_position(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        // TODO: Fix duplicate condition - determine correct condition for select_printing_color_binary
        // The condition below was unreachable due to duplicate with line above
        // Likely should check specific three/four values based on ESC/P spec
        /*
        else if one == 0x01 && two == 0x1f {
            match self.select_printing_color_binary(three, four, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        */
        else if one == 0x11 && two == 0x10 && three == 0x00 && four == 0x10 {
            match self.carriage_return_to_left_most_print_position(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if one == 0x11 && two == 0x10 && three == 0x00 && four == 0x11 {
            match self.exit_tiff_compressed_mode(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if one == 0x00 && two == 0x10 && three == 0x01 && four == 0x00 {
            match self.set_movx_unit_to_8_dots(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if one == 0x00 && two == 0x10 && three == 0x01 && four == 0x01 {
            match self.set_movx_unit_to_1_dot(data, instruction_ref) {
                Ok(_) => {}
                Err(_) => return Err(ESCParserError::InvalidESCInstruction)
            }
        }


        Ok(instruction)
    }


    pub fn print_data(&mut self, data: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let mut characters = vec![];

        loop {
            match data.pop() {
                None => break,
                Some(c) => {
                    if c == 0x1b {
                        data.push(c);
                        break;
                    }
                    else if !(32..=126).contains(&c) {
                        break;
                    }
                    else {
                        characters.push(c)
                    }
                }
            }
        }

        let instruction = ESCInstruction {
            prefix: 0x00,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: characters.clone(),
            action: Some(Box::new(ESCPrintData::new(&mut characters)))
        };

        Ok(instruction)
    }



    pub fn open_parentheses_instruction(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                let _res = match char {
                    0x43 => { // 67, C
                        instruction.instruction_secondary = char;
                        match instruction.prefix {
                            0x1b => self.set_page_length_in_defined_unit(data, instruction), // ESC
                            0x1c => {
                                // TODO: implement Select code conversion method
                                return Err(ESCParserError::InvalidESCInstruction)
                            }, // FS
                            _ => return Err(ESCParserError::InvalidESCInstruction)
                        }
                    }
                    0x63 => { // 99, c
                        instruction.instruction_secondary = char;
                        self.set_page_length_in_defined_unit(data, instruction)
                    }
                    0x56 => { // 86, V
                        instruction.instruction_secondary = char;
                        match instruction.prefix {
                            0x1b => self.set_absolute_vertical_print_position(data, instruction), // ESC
                            0x1d => {
                                // TODO: implement Paper cut
                                return Err(ESCParserError::InvalidESCInstruction)
                            }, // GS
                            _ => return Err(ESCParserError::InvalidESCInstruction)
                        }
                    }
                    0x76 => { // 118, v
                        instruction.instruction_secondary = char;
                        self.set_relative_vertical_print_position(data, instruction)
                    }
                    0x55 => { // 85, U
                        instruction.instruction_secondary = char;
                        self.set_unit(data, instruction)
                    }
                    0x74 => { // 116, t
                        instruction.instruction_secondary = char;
                        self.assign_character_table(data, instruction)
                    }
                    0x2d => { // 45, -
                        instruction.instruction_secondary = char;
                        self.select_line_score(data, instruction)
                    }
                    0x5e => { // 94, ^
                        instruction.instruction_secondary = char;
                        self.print_data_as_characters(data, instruction)
                    }
                    0x47 => { // 71, G
                        instruction.instruction_secondary = char;
                        self.select_graphics_mode(data, instruction)
                    }
                    0x69 => { // 105, i
                        instruction.instruction_secondary = char;
                        self.select_microweave_print_mode(data, instruction)
                    }
                    0x42 => { // 66, B
                        instruction.instruction_secondary = char;
                        self.bar_code_setup_and_print(data, instruction)
                    }
                    0x4c => { // 76, L
                        instruction.instruction_secondary = char;
                        match instruction.prefix {
                            0x1c => self.select_label_and_black_mark_control(data, instruction), // FS
                            0x1d => self.define_nv_download_graphics_data(false, false, data, instruction), // GS
                            _ => return Err(ESCParserError::InvalidESCInstruction)
                        }
                    },
                    0x6b => { // 107, k
                        instruction.instruction_secondary = char;
                        // TODO: implement 2-dimensional code commands
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x59 => { // 89, Y
                        instruction.instruction_secondary = char;
                        // TODO: implement Specify batch print
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x41 => { // 65, A - for GS
                        instruction.instruction_secondary = char;
                        self.execute_test_print(data, instruction)
                    },
                    0x44 => { // 68, D
                        instruction.instruction_secondary = char;
                        // TODO: implement Enable/disable real-time command
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x48 => { // 72, H
                        instruction.instruction_secondary = char;
                        // TODO: implement Request transmission of response or status
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x4b => { // 75, K
                        instruction.instruction_secondary = char;
                        // TODO: implement Select print control method(s)
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    /*
                    0x41 => { // 65, A - for ESC
                        instruction.instruction_secondary = char;
                        // TODO: implement Control beeper tones
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    */
                    0x51 => { // 81, Q
                        instruction.instruction_secondary = char;
                        // TODO: implement Commands for drawing graphics
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x45 => { // 69, E
                        instruction.instruction_secondary = char;
                        // TODO: implement Group of commands for receipt enhancement control
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x50 => { // 80, P
                        // TODO: implement Page mode control
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    0x4e => { // 78, N - for GS
                        // TODO: implement Select character effects
                        return Err(ESCParserError::InvalidESCInstruction)
                    }
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                };
            }
        };

        Ok(())
    }


    pub fn eight_instruction(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                let _res = match char {
                    0x4c => { // 76, L
                        instruction.instruction_secondary = char;
                        match instruction.prefix {
                            0x1d => self.define_nv_download_graphics_data(true, false, data, instruction), // GS
                            _ => return Err(ESCParserError::InvalidESCInstruction)
                        }
                    },
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                };
            }
        };

        Ok(())
    }


    pub fn c_instruction(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                let _res = match char {
                    0x33 => { // 51, 3
                        instruction.instruction_secondary = char;
                        self.select_paper_sensor_to_output_paper_end_signals(data, instruction)
                    }
                    0x34 => { // 52, 4
                        instruction.instruction_secondary = char;
                        self.select_paper_sensor_to_stop_printing(data, instruction)
                    }
                    0x35 => { // 53, 5
                        instruction.instruction_secondary = char;
                        self.enable_disable_panel_buttons(data, instruction)
                    }
                    _ => {
                        data.push(char);
                        self.set_horizontal_motion_index(data, instruction)
                    }
                };
            }
        };

        Ok(())
    }


    pub fn carriage_return(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0d,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCCarriageReturn::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn line_feed(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0a,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCLineFeed::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn form_feed(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0c,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCFormFeed::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn print_data_in_page_mode(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0c,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCPrintDataInPageMode::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn tab_horizontally(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x09,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCTabHorizontally::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn tab_vertically(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0b,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCTabVertically::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn backspace(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x08,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCBackspace::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn select_condensed_printing_no_esc(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0f,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCSelectCondensedPrinting::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn cancel_condensed_printing(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x12,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCCancelCondensedPrinting::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn select_double_width_printing_one_line_no_esc(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x0e,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCSelectDoubleWidthPrintingOneLine::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn cancel_double_width_printing_one_line(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x14,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCCancelDoubleWidthPrintingOneLine::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn beeper(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x07,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCBeeper::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn cancel_line(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x18,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCCancelLine::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn delete_last_character_in_buffer(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x18,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCDeleteLastCharacterInBuffer::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn select_printer(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x11,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCSelectPrinter::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn deselect_printer(&mut self, _: &mut Vec<u8>) -> Result<ESCInstruction, ESCParserError> {
        let instruction = ESCInstruction {
            prefix: 0x13,
            instruction_primary: 0,
            instruction_secondary: 0,
            data: vec![],
            action: Some(Box::new(ESCDeselectPrinter::new(vec![])))
        };

        Ok(instruction)
    }

    pub fn print_mode_for_kanji_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n);

        instruction.action = Some(Box::new(ESCPrintModeForKanjiCharacters::new(&mut instruction_data)));
        instruction.data = instruction_data;

        Ok(())
    }

    pub fn select_kanji_character_code_system(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n);

        instruction.action = Some(Box::new(ESCSelectKanjiCharacterCodeSystem::new(&mut instruction_data)));
        instruction.data = instruction_data;

        Ok(())
    }

    pub fn turn_quadruple_size_mode_on_off_for_kanji_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n);

        instruction.action = Some(Box::new(ESCTurnQuadrupleSizeModeOnOffForKanjiCharacters::new(&mut instruction_data)));
        instruction.data = instruction_data;

        Ok(())
    }

    pub fn transfer_raster_graphics_data(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n);

        for _ in 0..n {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.action = Some(Box::new(ESCTransferRasterGraphicsData::new(&mut instruction_data)));
        instruction.data = instruction_data;

        Ok(())
    }

    pub fn set_relative_horizontal_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetRelativeHorizontalPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_relative_vertical_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetRelativeVerticalPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_buffer_data(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCPrintBufferData::new(vec![])));
        Ok(())
    }

    pub fn select_printing_color_binary(&mut self, three: u8, four: u8, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectPrintingColor::new(&mut vec![three, four])));
        instruction.data = vec![three, four];
        Ok(())
    }

    pub fn carriage_return_to_left_most_print_position(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCarriageReturn::new(vec![])));
        Ok(())
    }

    pub fn select_kanji_character_mode(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectKanjiCharacterMode::new(vec![])));
        Ok(())
    }

    pub fn cancel_kanji_character_mode(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelKanjiCharacterMode::new(vec![])));
        Ok(())
    }

    pub fn exit_tiff_compressed_mode(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCExitTiffCompressedMode::new(vec![])));
        Ok(())
    }

    pub fn set_movx_unit_to_8_dots(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSetMovxUnitTo8Dots::new(vec![])));
        Ok(())
    }

    pub fn set_movx_unit_to_1_dot(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSetMovxUnitTo1Dot::new(vec![])));
        Ok(())
    }

    pub fn start_end_macro_definition(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(StartEndMacroDefinition::new(vec![])));
        Ok(())
    }

    pub fn set_page_length_in_defined_unit(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ml = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let mh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, ml, mh];
        instruction.action = Some(Box::new(ESCSetPageLengthInDefinedUnit::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_page_format(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let tl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let th = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let bl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let bh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, tl, th, bl, bh];
        instruction.action = Some(Box::new(ESCSetPageFormat::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_page_length_in_lines_or_inches(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(char) => {
                match char {
                    0x00 => { // set in inches
                        match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) => c
                        }
                    }
                    _ => char // set in lines
                }
            }
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetPageLengthInLinesOrInches::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_print_position_to_line_beginning(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetPrintPositionToLineBeginning::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_bottom_margin(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetBottomMargin::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn cancel_bottom_margin(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelBottomMargin::new(vec![])));
        Ok(())
    }

    pub fn set_right_margin(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetRightMargin::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_left_margin(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetLeftMargin::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_left_margin_gs(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetLeftMarginGS::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_horizontal_and_vertical_motion_units(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let x = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let y = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![x, y];
        instruction.action = Some(Box::new(ESCSetHorizontalAndVerticalMotionUnits::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn set_printing_area_width(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetPrintingAreaWidth::new(&mut instruction.data.clone())));

        Ok(())
    }



    pub fn set_relative_vertical_print_position_in_page_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetRelativeVerticalPrintPositionInPageMode::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_cut_mode_and_cut_paper(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        if m == 66 {
            let n = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };
            instruction.data = vec![m, n];
        }
        else {
            instruction.data = vec![m];
        }

        instruction.action = Some(Box::new(ESCSelectCutModeAndCutPaper::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_absolute_horizontal_print_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetAbsoluteHorizontalPrintPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_relative_horizontal_print_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetRelativeHorizontalPrintPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_absolute_vertical_print_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ml = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let mh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, ml, mh];
        instruction.action = Some(Box::new(ESCSetAbsoluteVerticalPrintPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_relative_vertical_print_position(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ml = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let mh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, ml, mh];
        instruction.action = Some(Box::new(ESCSetRelativeVerticalPrintPosition::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn advance_print_position_vertically(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCAdvancePrintPositionVertically::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_and_feed_paper(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCPrintAndFeedPaper::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_on_off_upside_down_printing_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnOnOffUpsideDownPrintingMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn horizontal_or_vertical_skip(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![m, n];
        instruction.action = Some(Box::new(ESCHorizontalOrVerticalSkip::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_unit(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, m];
        instruction.action = Some(Box::new(ESCSetUnit::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_1_8_inch_line_spacing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect18InchLineSpacing::new(vec![])));
        Ok(())
    }

    pub fn select_1_6_inch_line_spacing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect16InchLineSpacing::new(vec![])));
        Ok(())
    }

    pub fn select_default_line_spacing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectDefaultLineSpacing::new(vec![])));
        Ok(())
    }

    pub fn set_n_180_or_216_inch_line_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetN180Or216InchLineSpacing::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_line_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetLineSpacing::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_barcode_width(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetBarcodeWidth::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn transmit_status(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTransmitStatus::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn transmit_printer_id(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTransmitPrinterID::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn enable_disable_automatic_status_back(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCEnableDisableAutomaticStatusBack::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn enable_disable_automatic_status_back_ink(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCEnableDisableAutomaticStatusBackInk::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_kanji_character_font(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let _a = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let pl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ph = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let f = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![pl, ph, f, n];
        instruction.action = Some(Box::new(ESCSelectKanjiCharacterFont::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn enable_disable_automatic_status_back_extended(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let _e = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let pl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ph = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![pl, ph, m, n];
        instruction.action = Some(Box::new(ESCEnableDisableAutomaticStatusBackExtended::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn execute_test_print(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let pl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ph = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![pl, ph, m, n];
        instruction.action = Some(Box::new(ESCExecuteTestPrint::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_font_for_human_readable_interpretation_hri_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectFontForHumanReadableInterpretationHRICharacters::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_barcode_height(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectBarcodeHeight::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_white_black_reverse_printing_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnWhiteBlackReversePrintingMode::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_printing_position_of_hri_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPrintingPositionOfHRICharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_n_360_inch_line_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetN360InchLineSpacing::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_n_60_or_72_inch_line_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetN60Or72InchLineSpacing::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_7_72_inch_line_spacing(&mut self, _data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect772InchLineSpacing::new(vec![])));
        Ok(())
    }

    pub fn set_horizontal_tabs(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        loop {
            match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => {
                    match c {
                        0 => {
                            break
                        }
                        _ => {
                            instruction_data.push(c);
                        }
                    }
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSetHorizontalTabs::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_vertical_tabs(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        loop {
            match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => {
                    match c {
                        0 => {
                            break
                        }
                        _ => {
                            instruction_data.push(c);
                        }
                    }
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSetVerticalTabs::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_vertical_tabs_in_vfu_channels(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        loop {
            match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => {
                    match c {
                        0 => {
                            break
                        }
                        _ => {
                            instruction_data.push(c);
                        }
                    }
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSetVerticalTabsInVfuChannels::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_vertical_tab_channel(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![m];
        instruction.action = Some(Box::new(ESCSelectVerticalTabChannel::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn set_absolute_vertical_print_position_in_page_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetAbsoluteVerticalPrintPositionInPageMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_fixed_tab_increment(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![m, n];
        instruction.action = Some(Box::new(ESCSetFixedTabIncrement::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_justification(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectJustification::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_character_size(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectCharacterSize::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn assign_character_table(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let d1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let d2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let d3 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, d1, d2, d3];
        instruction.action = Some(Box::new(ESCAssignCharacterTable::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn execute_macro(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let r = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let t = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![r, t, m];
        instruction.action = Some(Box::new(ESCExecuteMacro::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_character_table(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectCharacterTable::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_an_international_character_set(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectAnInternationalCharacterSet::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn define_user_defined_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n);

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        if self.character_mode == CharacterMode::LQ {
            match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => {
                    match c {
                        0 => (),
                        _ => return Err(ESCParserError::InvalidESCInstruction)
                    }
                }
            };
        }

        for _ in n..=m {
            if self.parser_mode != ESCMode::EscP9Pin {
                let a0 = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(a0);
            }

            let a1 = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(a1);

            if self.parser_mode != ESCMode::EscP9Pin {
                let a2 = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(a2);
            }
            else if self.character_mode == CharacterMode::LQ {
                match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => {
                        match c {
                            0 => (),
                            _ => return Err(ESCParserError::InvalidESCInstruction)
                        }
                    }
                };
            }

            let char_width_multiplier = match self.character_setting {
                CharacterSetting::Normal => 3,
                CharacterSetting::SuperSubScript => 2
            };

            for _ in 0..a1*char_width_multiplier {
                match data.pop() {
                    None => instruction_data.push(0),
                    Some(c) => {
                        instruction_data.push(c);
                    }
                };
            }
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCDefineUserDefinedCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn copy_rom_to_ram(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => {
                match c {
                    0 => (),
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n, m];
        instruction.action = Some(Box::new(ESCCopyRomToRam::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_user_defined_set(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectUserDefinedSet::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_lq_or_draft(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        match n {
            0 | 48 => self.character_mode = CharacterMode::Draft,
            1 | 49 => self.character_mode = CharacterMode::LQ,
            _ => return Err(ESCParserError::InvalidESCInstruction)
        }

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectLQOrDraft::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_typeface(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectTypeface::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_font_by_pitch_and_point(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![m, nl, nh];
        instruction.action = Some(Box::new(ESCSelectFontByPitchAndPoint::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_horizontal_motion_index(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh];
        instruction.action = Some(Box::new(ESCSetHorizontalMotionIndex::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_10_5_point_10_cpi(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect105Point10Cpi::new(vec![])));
        Ok(())
    }

    pub fn select_10_5_point_12_cpi(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect105Point12Cpi::new(vec![])));
        Ok(())
    }

    pub fn select_character_font(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectCharacterFont::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_10_5_point_15_cpi(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelect105Point15Cpi::new(vec![])));
        Ok(())
    }

    pub fn turn_proportional_mode_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnProportionalModeOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_intercharacter_space(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetIntercharacterSpace::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_right_side_character_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetRightSideCharacterSpace::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_bold_font(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectBoldFont::new(vec![])));
        Ok(())
    }

    pub fn cancel_bold_font(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelBoldFont::new(vec![])));
        Ok(())
    }

    pub fn select_italic_font(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectItalicFont::new(vec![])));
        Ok(())
    }

    pub fn cancel_italic_font(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelItalicFont::new(vec![])));
        Ok(())
    }

    pub fn master_select(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCMasterSelect::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_print_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPrintMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_double_strike_printing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectDoubleStrikePrinting::new(vec![])));
        Ok(())
    }

    pub fn cancel_double_strike_printing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelDoubleStrikePrinting::new(vec![])));
        Ok(())
    }

    pub fn turn_underline_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnUnderlineOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_underline_on_off_for_kanji_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnUnderlineOnOffForKanjiCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_line_score(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let d1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let d2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, m, d1, d2];
        instruction.action = Some(Box::new(ESCSelectLineScore::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_superscript_subscript_printing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectSuperscriptSubscriptPrinting::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_standard_mode(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectStandardMode::new(vec![])));
        Ok(())
    }

    pub fn cancel_superscript_subscript_printing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelSuperscriptSubscriptPrinting::new(vec![])));
        Ok(())
    }

    pub fn select_print_direction_in_page_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPrintDirectionInPageMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_character_style(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectCharacterStyle::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_condensed_printing(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectCondensedPrinting::new(vec![])));
        Ok(())
    }

    pub fn select_double_width_printing_one_line(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectDoubleWidthPrintingOneLine::new(vec![])));
        Ok(())
    }

    pub fn turn_double_width_printing_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnDoubleWidthPrintingOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_printing_area_in_page_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let xl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let xh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let yl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let yh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let dxl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let dxh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let dyl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let dyh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![xl, xh, yl, yh, dxl, dxh, dyl, dyh];
        instruction.action = Some(Box::new(ESCSetPrintingAreaInPageMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_double_height_printing_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnDoubleHeightPrintingOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_data_as_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = (u32::from(nh) * 256) + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCPrintDataAsCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn enable_printing_of_upper_control_codes(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCEnablePrintingOfUpperControlCodes::new(vec![])));
        Ok(())
    }

    pub fn enable_upper_control_codes(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCEnableUpperControlCodes::new(vec![])));
        Ok(())
    }

    pub fn enable_printing_of_control_codes(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCEnablePrintingOfControlCodes::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_printing_of_upper_control_codes(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPrintingOfUpperControlCodes::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn control_paper_loading_ejecting(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCControlPaperLoadingEjecting::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_unidirectional_mode_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurnUnidirectionalModeOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn unidirectional_mode_one_line(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCUnidirectionalModeOneLine::new(vec![])));
        Ok(())
    }

    pub fn disable_paper_out_detector(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCDisablePaperOutDetector::new(vec![])));
        Ok(())
    }

    pub fn enable_paper_out_detector(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCEnablePaperOutDetector::new(vec![])));
        Ok(())
    }

    pub fn select_low_speed_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectLowSpeedMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_label_and_black_mark_control(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let pl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let ph = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let f = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![pl, ph, f];
        instruction.action = Some(Box::new(ESCSelectLabelAndBlackMarkControl::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_graphics_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![nl, nh, m];
        instruction.action = Some(Box::new(ESCSelectGraphicsMode::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_paper_sensor_to_output_paper_end_signals(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPaperSensorToOutputPaperEndSignals::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_paper_sensor_to_stop_printing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPaperSensorToStopPrinting::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn enable_disable_panel_buttons(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCEnableDisablePanelButtons::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn user_defined_kanji_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let c1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c1);

        let c2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c2);

        let k = u32::try_from(32).unwrap();

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCUserDefinedKanjiCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn cancel_user_defined_kanji_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let c1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c1);

        let c2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c2);

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCCancelUserDefinedKanjiCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn set_kanji_character_spacing(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let n1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n1);

        let n2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(n2);

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSetKanjiCharacterSpacing::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_microweave_print_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => {
                match c {
                    1 => {}
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => {
                match c {
                    0 => {}
                    _ => return Err(ESCParserError::InvalidESCInstruction)
                }
            }
        };

        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectMicroweavePrintMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_raster_graphics_or_enter_tiff_compressed_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let c = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => {
                match c {
                    2 => {
                        let v = match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) => c
                        };

                        instruction_data.push(v);

                        let h = match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) => c
                        };

                        match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) =>  {
                                match c {
                                    1 => {}
                                    _ => return Err(ESCParserError::InvalidESCInstruction)
                                }
                            }
                        };

                        match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) =>  {
                                match c {
                                    0 => {}
                                    _ => return Err(ESCParserError::InvalidESCInstruction)
                                }
                            }
                        };

                        match data.pop() {
                            None => return Err(ESCParserError::InvalidESCInstruction),
                            Some(c) =>  {
                                match c {
                                    0 => {}
                                    _ => return Err(ESCParserError::InvalidESCInstruction)
                                }
                            }
                        };

                        instruction.data = vec![v, h];
                        instruction.action = Some(Box::new(ESCEnterTiffCompressedMode::new(&mut instruction.data.clone())));
                        return Ok(())
                    }
                    _ => c
                }
            }
        };

        instruction_data.push(c);

        let v = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(v);

        let h = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(h);

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(m) * ((u32::from(nh) * 256 + u32::from(nl) + 7) / 8);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCPrintRasterGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_bit_image(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let columns = u32::from(nh) * 256 + u32::from(nl);

        let k = match m {
            0 => 1,
            1 => 1,
            2 => 1,
            3 => 1,
            4 => 1,
            6 => 1,
            32 => 3,
            33 => 3,
            38 => 3,
            39 => 3,
            40 => 3,
            71 => 6,
            72 => 6,
            73 => 6,
            _ => return Err(ESCParserError::InvalidESCInstruction)
        } * columns;

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelectBitImage::new(&mut instruction.data.clone())));

        Ok(())
    }



    pub fn define_windows_bmp_download_graphics_data(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);


        let f = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(f);

        let a = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(a);

        let kc1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(kc1);

        let kc2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(kc2);

        let b = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(b);

        let c = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c);

        // TODO for windows:
        // https://download4.epson.biz/sec_pubs/pos/reference_en/escpos/gs_cd_fn67.html
        // https://en.wikipedia.org/wiki/BMP_file_format

        let k = u32::try_from(0).unwrap();

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCDefineWindowsBMPGraphicsData::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_nv_download_graphics_data(&mut self, is_extended: bool, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        if is_extended {
            let n = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(n);
        }

        instruction.action = Some(Box::new(ESCPrintGraphicsData::new(&mut instruction_data)));
        Ok(())
    }

    // https://download4.epson.biz/sec_pubs/pos/reference_en/escpos/gs_lparen_cl.html
    pub fn define_nv_download_graphics_data(&mut self, is_extended: bool, is_basic: bool, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        if is_extended {
            let p1 = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(p1);

            let p2 = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(p2);

            let p3 = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(p3);

            let p4 = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(p4);
        }
        else if is_basic { /* No additional */ }
        else {
            let pl = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(pl);

            let ph = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(ph);
        }


        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let f = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(f);

        if m == 48 {
            match f {
                0 | 48 |
                2 | 50 |
                3 | 51 |
                4 | 52 => {
                    // Transmit the NV graphics memory capacity
                    // Print the graphics data in the print buffer
                    // Transmit the remaining capacity of the NV graphics memory
                    // Transmit the remaining capacity of the download graphics memory
                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                1 | 49 | 85 => {
                    // Set the reference standard dot density for graphics
                    // Print the specified download graphics data
                    let x = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(x);

                    let y = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(y);

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                64 | 80 => {
                    // Transmit the key code list for defined NV graphics
                    // Transmit the key code list for defined download graphics
                    let d1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(d1);

                    let d2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(d2);

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                65 | 81 => {
                    // Delete all NV graphics data
                    // Delete all download graphics data
                    let d1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(d1);

                    let d2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(d2);

                    let d3 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(d3);

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                66 | 82 => {
                    // Delete the specified NV graphics data
                    // Delete the specified download graphics data
                    let kc1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc1);

                    let kc2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc2);

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                67 | 83 => {
                    // Define the NV graphics data (raster format)
                    // Define the download graphics data (raster format)
                    let a = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(a);

                    let kc1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc1);

                    let kc2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc2);

                    let b = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(b);

                    let xl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xl);

                    let xh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xh);

                    let yl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yl);

                    let yh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yh);

                    let k = ((u32::from(xl) + u32::from(xh) * 256 + 7) / 8) * (u32::from(yl) + u32::from(yh) * 256);

                    for _ in 0..b {
                        let c = data.pop().unwrap_or_default();

                        instruction_data.push(c);

                        for _ in 0..k {
                            let d = data.pop().unwrap_or_default();

                            instruction_data.push(d);
                        }
                    }

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                68 | 84 => {
                    // Define the NV graphics data (column format)
                    // Define the download graphics data (column format)
                    let a = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(a);

                    let kc1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc1);

                    let kc2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc2);

                    let b = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(b);

                    let xl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xl);

                    let xh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xh);

                    let yl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yl);

                    let yh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yh);

                    let k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256 + 7) / 8);

                    for _ in 0..b {
                        let c = data.pop().unwrap_or_default();

                        instruction_data.push(c);

                        for _ in 0..k {
                            let d = data.pop().unwrap_or_default();

                            instruction_data.push(d);
                        }
                    }

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                69 => { // Print the specified NV graphics data
                    let kc1 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc1);

                    let kc2 = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(kc2);

                    let x = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(x);

                    let y = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(y);

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                112 => {
                    // Store the graphics data in the print buffer (raster format)
                    let a = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(a);

                    let bx = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(bx);

                    let by = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(by);

                    let c = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(c);

                    let xl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xl);

                    let xh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xh);

                    let yl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yl);

                    let yh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yh);

                    let k = ((u32::from(xl) + u32::from(xh) * 256 + 7) / 8) * (u32::from(yl) + u32::from(yh) * 256);

                    for _ in 0..k {
                        let d = data.pop().unwrap_or_default();

                        instruction_data.push(d);
                    }

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                113 => {
                    // Store the graphics data in the print buffer (column format)
                    let a = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(a);

                    let bx = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(bx);

                    let by = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(by);

                    let c = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(c);

                    let xl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xl);

                    let xh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(xh);

                    let yl = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yl);

                    let yh = match data.pop() {
                        None => return Err(ESCParserError::InvalidESCInstruction),
                        Some(c) => c
                    };

                    instruction_data.push(yh);

                    let k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256 + 7) / 8);

                    for _ in 0..k {
                        let d = data.pop().unwrap_or_default();

                        instruction_data.push(d);
                    }

                    instruction.data = instruction_data;
                    instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
                }
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
        }
        else if m == 9 {
            let n = f;

            for _ in 0..n {
                let xl = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(xl);

                let xh = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(xh);

                let yl = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(yl);

                let yh = match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                };

                instruction_data.push(yh);

                let k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256) * 8);

                for _ in 0..k {
                    let d = data.pop().unwrap_or_default();

                    instruction_data.push(d);
                }
            }

            instruction.data = instruction_data;
            instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
        }
        else if m == 10 {
            let x = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(x);

            let y = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(y);

            let k = u32::from(x) * u32::from(y);

            for _ in 0..k {
                let d = data.pop().unwrap_or_default();

                instruction_data.push(d);
            }

            instruction.data = instruction_data;
            instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
        }
        else if m == 11 {
            let mm = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(m);

            let xs = match mm {
                0 | 48 => 1,
                1 | 49 => 2,
                2 | 50 => 1,
                3| 51 => 2,
                _ => 1
            };

            let ys = match mm {
                0 | 48 => 1,
                1 | 49 => 1,
                2 | 50 => 2,
                3| 51 => 2,
                _ => 1
            };

            let xl = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(xl);

            let xh = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(xh);

            let yl = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(yl);

            let yh = match data.pop() {
                None => return Err(ESCParserError::InvalidESCInstruction),
                Some(c) => c
            };

            instruction_data.push(yh);

            let k = ((u32::from(xl) + u32::from(xh) * 256) * xs) * ((u32::from(yl) + u32::from(yh) * 256) * ys);

            for _ in 0..k {
                let d = data.pop().unwrap_or_default();

                instruction_data.push(d);
            }

            instruction.data = instruction_data;
            instruction.action = Some(Box::new(ESCDefineGraphicsData::new(&mut instruction.data.clone(), is_extended, is_basic)));
        }
        else {
            return Err(ESCParserError::InvalidESCInstruction)
        }

        Ok(())
    }


    pub fn print_barcode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let n = {
            if m >= 65 {
                match data.pop() {
                    None => return Err(ESCParserError::InvalidESCInstruction),
                    Some(c) => c
                }
            }
            else {
                0
            }
        };

        instruction_data.push(n);

        let k = if n > 0 { n } else { 255 };

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    if n == 0
                        && c == 0 { break; }

                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCPrintBarcode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn reassign_bit_image_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n, m];
        instruction.action = Some(Box::new(ESCReassignBitImageMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn cancel_user_defined_characters(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCCancelUserDefinedCharacters::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_60_dpi_graphics(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(nh) * 256 + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelect60DpiGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_120_dpi_graphics(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(nh) * 256 + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelect120DpiGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }


    pub fn select_page_mode(&mut self, _data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCSelectPageMode::new(vec![])));
        Ok(())
    }


    pub fn select_120_dpi_double_speed_graphics(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(nh) * 256 + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelect120DpiDoubleSpeedGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_240_dpi_graphics(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(nh) * 256 + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelect240DpiGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_60_120_dpi_9_pin_graphics(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = u32::from(nh) * 256 + u32::from(nl);

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCSelect60120Dpi9PinGraphics::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_printing_color(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectPrintingColor::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn bar_code_setup_and_print(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let mut instruction_data = vec![];

        let nl = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nl);

        let nh = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(nh);

        let k = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(k);

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(m);

        let s = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(s);

        let v1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(v1);

        let v2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(v2);

        let c = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction_data.push(c);

        let control_bit_0 = c & 0b0000_0001;
        let _len = match k {
            0x00 => match control_bit_0 {
                0 => 0x0d,
                1 => 0x0c,
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
            0x01 => match control_bit_0 {
                0 => 0x08,
                1 => 0x07,
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
            0x02 => 0xff,
            0x03 => match control_bit_0 {
                0 => 0x0c,
                1 => 0x0b,
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
            0x04 => match control_bit_0 {
                0 => 0x0c,
                1 => 0x0b,
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
            0x05 => 0xff,
            0x06 => 0xff,
            0x07 => match control_bit_0 {
                0 => 0x0c,
                1 => 0x0b,
                _ => return Err(ESCParserError::InvalidESCInstruction)
            }
            _ => return Err(ESCParserError::InvalidESCInstruction)
        };

        for _ in 0..k {
            match data.pop() {
                None => instruction_data.push(0),
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        instruction.data = instruction_data;
        instruction.action = Some(Box::new(ESCBarCodeSetupAndPrint::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn initialize_printer(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCInitializePrinter::new(vec![])));
        Ok(())
    }

    pub fn cancel_msb_control(&mut self, _: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        instruction.action = Some(Box::new(ESCCancelMsbControl::new(vec![])));
        Ok(())
    }

    pub fn set_msb_to_0(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        self.set_most_significant_bit_to_zero = true;
        self.set_most_significant_bit_to_one = false;

        for i in 0..data.len() {
            data[i] = 0b0111_1111 & data.get(i).unwrap();
        }

        instruction.action = Some(Box::new(ESCSetMsbTo0::new(vec![])));
        Ok(())
    }

    pub fn set_peripheral_device(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSetPeripheralDevice::new(&mut instruction.data.clone())));
        Ok(())
    }

    pub fn set_msb_to_1(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        self.set_most_significant_bit_to_zero = false;
        self.set_most_significant_bit_to_one = true;

        for i in 0..data.len() {
            data[i] = 0b1000_0000 | data.get(i).unwrap();
        }

        instruction.action = Some(Box::new(ESCSetMsbTo1::new(vec![])));
        Ok(())
    }

    pub fn reverse_paper_feed(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCReversePaperFeed::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn select_immediate_print_mode(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCSelectImmediatePrintMode::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn print_and_feed_n_lines(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCPrintAndFeedNLines::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn turn_90_clockwise_rotation_mode_on_off(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];
        instruction.action = Some(Box::new(ESCTurn90ClockwiseRotationModeOnOff::new(&mut instruction.data.clone())));

        Ok(())
    }

    pub fn real_time_status_transmission(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];

        instruction.action = Some(Box::new(ESCRealTimeStatusTransmission::new(&mut instruction.data.clone())));
        Ok(())
    }

    pub fn real_time_request_to_printer(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n];

        instruction.action = Some(Box::new(ESCRealTimeRequestToPrinter::new(&mut instruction.data.clone())));
        Ok(())
    }

    pub fn real_time_generate_pulse(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let n = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let t = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![n, m, t];

        instruction.action = Some(Box::new(ESCRealTimeGeneratePulse::new(&mut instruction.data.clone())));
        Ok(())
    }

    pub fn generate_pulse(&mut self, data: &mut Vec<u8>, instruction: &mut ESCInstruction) -> Result<(), ESCParserError> {
        let m = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let t1 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        let t2 = match data.pop() {
            None => return Err(ESCParserError::InvalidESCInstruction),
            Some(c) => c
        };

        instruction.data = vec![m, t1, t2];

        instruction.action = Some(Box::new(ESCGeneratePulse::new(&mut instruction.data.clone())));
        Ok(())
    }

}






#[derive(Debug)]
struct ESCSelectKanjiCharacterMode {}

impl ESCSelectKanjiCharacterMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectKanjiCharacterMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Kanji Character Mode\n") }

    fn text(&self) -> &str { "\r" }
}


#[derive(Debug)]
struct ESCCancelKanjiCharacterMode {}

impl ESCCancelKanjiCharacterMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelKanjiCharacterMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Kanji Character Mode\n") }

    fn text(&self) -> &str { "\r" }
}




#[derive(Debug)]
struct ESCCarriageReturn {}

impl ESCCarriageReturn {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCarriageReturn {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Carriage Return\n") }

    fn text(&self) -> &str { "\r" }
}



#[derive(Debug)]
struct ESCLineFeed {}

impl ESCLineFeed {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCLineFeed {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Line Feed\n") }

    fn text(&self) -> &str { "\n" }
}

#[derive(Debug)]
struct ESCFormFeed {}

impl ESCFormFeed {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCFormFeed {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Form Feed\n") }

    fn text(&self) -> &str { " \x0c " }
}




#[derive(Debug)]
struct ESCPrintDataInPageMode {}

impl ESCPrintDataInPageMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCPrintDataInPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Form Feed\n") }

    fn text(&self) -> &str { " \x0c " }
}

#[derive(Debug)]
struct ESCTabHorizontally {}

impl ESCTabHorizontally {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCTabHorizontally {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Tab Horizontally\n") }

    fn text(&self) -> &str { " \x09 " }
}


#[derive(Debug)]
struct ESCTabVertically {}

impl ESCTabVertically {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCTabVertically {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Tab Vertically\n") }

    fn text(&self) -> &str { " \x0b " }
}



#[derive(Debug)]
struct ESCBackspace {}

impl ESCBackspace {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCBackspace {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Backspace\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectCondensedPrinting {}

impl ESCSelectCondensedPrinting {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectCondensedPrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Condensed Printing\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCPrintBufferData {}

impl ESCPrintBufferData {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCPrintBufferData {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Print buffer data\n") }

    fn text(&self) -> &str { " \x0b " }
}




#[derive(Debug)]
struct ESCCancelCondensedPrinting {}

impl ESCCancelCondensedPrinting {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelCondensedPrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Condensed Printing\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCSelectDoubleWidthPrintingOneLine {}

impl ESCSelectDoubleWidthPrintingOneLine {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectDoubleWidthPrintingOneLine {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Double Width Printing One Line\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCCancelDoubleWidthPrintingOneLine {}

impl ESCCancelDoubleWidthPrintingOneLine {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelDoubleWidthPrintingOneLine {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Double Width Printing One Line\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCBeeper {}

impl ESCBeeper {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCBeeper {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Beeper\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCCancelLine {}

impl ESCCancelLine {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelLine {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Line\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCDeleteLastCharacterInBuffer {}

impl ESCDeleteLastCharacterInBuffer {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCDeleteLastCharacterInBuffer {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Delete Last Character in Buffer\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectPrinter {}

impl ESCSelectPrinter {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectPrinter {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Printer\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCDeselectPrinter {}

impl ESCDeselectPrinter {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCDeselectPrinter {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Deselect Printer\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTransferRasterGraphicsData {
    data_length: u8,
    data: Vec<u8>
}

impl ESCTransferRasterGraphicsData {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        let mut instruction_data = vec![];

        for _ in 0..n {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            data_length: n,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCTransferRasterGraphicsData {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Transfer Raster Graphics Data\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetRelativeHorizontalPosition {
    left: u8,
    height: u8
}

impl ESCSetRelativeHorizontalPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh
        }
    }
}

impl ESCAction for ESCSetRelativeHorizontalPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Horizontal Position\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetRelativeHorizontalPrintPosition {
    left: u8,
    height: u8
}

impl ESCSetRelativeHorizontalPrintPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh
        }
    }
}

impl ESCAction for ESCSetRelativeHorizontalPrintPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Horizontal Print Position\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetRelativeVerticalPosition {
    left: u8,
    height: u8
}

impl ESCSetRelativeVerticalPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh
        }
    }
}

impl ESCAction for ESCSetRelativeVerticalPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Vertical Position\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectPrintingColor {
    color: ESCColor,
}

impl ESCSelectPrintingColor {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let three = data.pop().unwrap_or_default();

        let four = data.pop().unwrap_or(127);

        let mut color = ESCColor::Black;

        if four == 127 {
            color = match three {
                0 => ESCColor::Black,
                1 => ESCColor::Magenta,
                2 => ESCColor::Cyan,
                3 => ESCColor::Violet,
                4 => ESCColor::Yellow,
                5 => ESCColor::Red,
                6 => ESCColor::Green,
                _ => ESCColor::Black
            };
        }
        else if four == 0x01 { color = ESCColor::Yellow; }
        else if four == 0x00 {
            if three == 0x00 { color = ESCColor::Black; }
            else if three == 0x01 { color = ESCColor::Magenta; }
            else if three == 0x10 { color = ESCColor::Cyan; }
        }

        Self {
            color
        }
    }
}

impl ESCAction for ESCSelectPrintingColor {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Vertical Position\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCExitTiffCompressedMode {}

impl ESCExitTiffCompressedMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCExitTiffCompressedMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Exit Tiff Compressed Mode\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSetMovxUnitTo8Dots {}

impl ESCSetMovxUnitTo8Dots {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSetMovxUnitTo8Dots {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Movx Unit To 8 Dots\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSetMovxUnitTo1Dot {}

impl ESCSetMovxUnitTo1Dot {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSetMovxUnitTo1Dot {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Movx Unit To 1 Dot\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct StartEndMacroDefinition {}

impl StartEndMacroDefinition {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for StartEndMacroDefinition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Movx Unit To 1 Dot\n") }

    fn text(&self) -> &str { "" }
}






#[derive(Debug)]
struct ESCSetPageLengthInDefinedUnit {
    n_left: u8,
    n_height: u8,
    m_left: u8,
    m_height: u8
}

impl ESCSetPageLengthInDefinedUnit {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let ml = data.pop().unwrap_or_default();

        let mh = data.pop().unwrap_or_default();

        Self {
            n_left: nl,
            n_height: nh,
            m_left: ml,
            m_height: mh,
        }
    }
}

impl ESCAction for ESCSetPageLengthInDefinedUnit {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Page Length In Defined Unit\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSetPageFormat {
    n_left: u8,
    n_height: u8,
    top_margin_left: u8,
    top_margin_height: u8,
    bottom_margin_left: u8,
    bottom_margin_height: u8
}

impl ESCSetPageFormat {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let tl = data.pop().unwrap_or_default();

        let th = data.pop().unwrap_or_default();

        let bl = data.pop().unwrap_or_default();

        let bh = data.pop().unwrap_or_default();

        Self {
            n_left: nl,
            n_height: nh,
            top_margin_left: tl,
            top_margin_height: th,
            bottom_margin_left: bl,
            bottom_margin_height: bh,
        }
    }
}

impl ESCAction for ESCSetPageFormat {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Page Format\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSetPageLengthInLinesOrInches {
    is_lines: bool,
    count: u8
}

impl ESCSetPageLengthInLinesOrInches {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let mut is_lines = true;
        let n = match data.pop() {
            None => 0,
            Some(char) => {
                match char {
                    0x00 => { // set in inches
                        is_lines = false;
                        data.pop().unwrap_or_default()
                    }
                    _ => char // set in lines
                }
            }
        };

        Self {
            is_lines,
            count: n
        }
    }
}

impl ESCAction for ESCSetPageLengthInLinesOrInches {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Page Length in Lines Or Inches\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetBottomMargin {
    bottom_margin: u8
}

impl ESCSetBottomMargin {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            bottom_margin: n
        }
    }
}

impl ESCAction for ESCSetBottomMargin {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Bottom Margin\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCCancelBottomMargin {}

impl ESCCancelBottomMargin {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelBottomMargin {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Bottom Margin\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetRightMargin {
    right_margin: u8
}

impl ESCSetRightMargin {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            right_margin: n
        }
    }
}

impl ESCAction for ESCSetRightMargin {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Right Margin\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetLeftMargin {
    left_margin: u8
}

impl ESCSetLeftMargin {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            left_margin: n
        }
    }
}

impl ESCAction for ESCSetLeftMargin {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Left Margin\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetAbsoluteHorizontalPrintPosition {
    left: u8,
    height: u8
}

impl ESCSetAbsoluteHorizontalPrintPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh
        }
    }
}

impl ESCAction for ESCSetAbsoluteHorizontalPrintPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Absolute Horizontal Print Position\n") }

    fn text(&self) -> &str { "" }
}







#[derive(Debug)]
struct ESCSetLeftMarginGS {
    left: u8,
    height: u8
}

impl ESCSetLeftMarginGS {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh
        }
    }
}

impl ESCAction for ESCSetLeftMarginGS {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Left Margin\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetHorizontalAndVerticalMotionUnits {
    x: u8,
    y: u8
}

impl ESCSetHorizontalAndVerticalMotionUnits {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let x = data.pop().unwrap_or_default();

        let y = data.pop().unwrap_or_default();

        Self {
            x,
            y
        }
    }
}

impl ESCAction for ESCSetHorizontalAndVerticalMotionUnits {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Horizontal and Vertical Motion Units\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSetPrintingAreaWidth {
    nl: u8,
    nh: u8
}

impl ESCSetPrintingAreaWidth {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            nl,
            nh
        }
    }
}

impl ESCAction for ESCSetPrintingAreaWidth {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Printing Area Width\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetRelativeVerticalPrintPositionInPageMode {
    nl: u8,
    nh: u8
}

impl ESCSetRelativeVerticalPrintPositionInPageMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            nl,
            nh
        }
    }
}

impl ESCAction for ESCSetRelativeVerticalPrintPositionInPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Vertical Print Position In Page Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectCutModeAndCutPaper {
    m: u8,
    n: u8
}

impl ESCSelectCutModeAndCutPaper {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let n = if m == 66 {
            data.pop().unwrap_or_default()
        }
        else {
            0
        };

        Self {
            m,
            n
        }
    }
}

impl ESCAction for ESCSelectCutModeAndCutPaper {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Cut Mode And Cut Paper\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetAbsoluteVerticalPrintPosition {
    n_left: u8,
    n_height: u8,
    m_left: u8,
    m_height: u8
}

impl ESCSetAbsoluteVerticalPrintPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let ml = data.pop().unwrap_or_default();

        let mh = data.pop().unwrap_or_default();

        Self {
            n_left: nl,
            n_height: nh,
            m_left: ml,
            m_height: mh,
        }
    }
}

impl ESCAction for ESCSetAbsoluteVerticalPrintPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Absolute Vertical Print Position\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetAbsoluteVerticalPrintPositionInPageMode {
    n_left: u8,
    n_height: u8
}

impl ESCSetAbsoluteVerticalPrintPositionInPageMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            n_left: nl,
            n_height: nh
        }
    }
}

impl ESCAction for ESCSetAbsoluteVerticalPrintPositionInPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Absolute Vertical Print Position in Page Mode\n") }

    fn text(&self) -> &str { "" }
}











#[derive(Debug)]
struct ESCSetRelativeVerticalPrintPosition {
    n_left: u8,
    n_height: u8,
    m_left: u8,
    m_height: u8
}

impl ESCSetRelativeVerticalPrintPosition {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let ml = data.pop().unwrap_or_default();

        let mh = data.pop().unwrap_or_default();

        Self {
            n_left: nl,
            n_height: nh,
            m_left: ml,
            m_height: mh,
        }
    }
}

impl ESCAction for ESCSetRelativeVerticalPrintPosition {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Relative Vertical Print Position\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCAdvancePrintPositionVertically {
    count: u8
}

impl ESCAdvancePrintPositionVertically {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCAdvancePrintPositionVertically {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Advance Print Position Vertically\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCPrintAndFeedPaper {
    count: u8
}

impl ESCPrintAndFeedPaper {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCPrintAndFeedPaper {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Print and Feed Paper\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCTurnOnOffUpsideDownPrintingMode {
    count: u8
}

impl ESCTurnOnOffUpsideDownPrintingMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCTurnOnOffUpsideDownPrintingMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn On/Off Upside-Down Printing Mode\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCHorizontalOrVerticalSkip {
    n: u8,
    m: u8
}

impl ESCHorizontalOrVerticalSkip {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        Self {
            n,
            m,
        }
    }
}

impl ESCAction for ESCHorizontalOrVerticalSkip {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Horizontal Or Vertical Skip\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetUnit {
    left: u8,
    height: u8,
    m: u8
}

impl ESCSetUnit {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        Self {
            left: nl,
            height: nh,
            m
        }
    }
}

impl ESCAction for ESCSetUnit {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Unit\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelect18InchLineSpacing {}

impl ESCSelect18InchLineSpacing {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect18InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 1/8 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCSelect16InchLineSpacing {}

impl ESCSelect16InchLineSpacing {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect16InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 1/6 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectDefaultLineSpacing {}

impl ESCSelectDefaultLineSpacing {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectDefaultLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Default Line Spacing\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetN180Or216InchLineSpacing {
    count: u8
}

impl ESCSetN180Or216InchLineSpacing {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetN180Or216InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set N 180 Or 216 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetLineSpacing {
    count: u8
}

impl ESCSetLineSpacing {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Line Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetBarcodeWidth {
    count: u8
}

impl ESCSetBarcodeWidth {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetBarcodeWidth {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Barcode Width\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCPrintModeForKanjiCharacters {
    count: u8
}

impl ESCPrintModeForKanjiCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCPrintModeForKanjiCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Print Mode for Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCTurnQuadrupleSizeModeOnOffForKanjiCharacters {
    count: u8
}

impl ESCTurnQuadrupleSizeModeOnOffForKanjiCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCTurnQuadrupleSizeModeOnOffForKanjiCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Quadruple Size Mode On/Off for Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectKanjiCharacterCodeSystem {
    count: u8
}

impl ESCSelectKanjiCharacterCodeSystem {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectKanjiCharacterCodeSystem {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Kanji Character Code System\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCTransmitStatus {
    count: u8
}

impl ESCTransmitStatus {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCTransmitStatus {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Transmit Status\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCTransmitPrinterID {
    n: u8
}

impl ESCTransmitPrinterID {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCTransmitPrinterID {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Transmit Printer ID\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCEnableDisableAutomaticStatusBack {
    count: u8
}

impl ESCEnableDisableAutomaticStatusBack {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCEnableDisableAutomaticStatusBack {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable/Disable Automatic Status Back\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnableDisableAutomaticStatusBackInk {
    count: u8
}

impl ESCEnableDisableAutomaticStatusBackInk {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCEnableDisableAutomaticStatusBackInk {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable/Disable Automatic Status Back Ink\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnableDisableAutomaticStatusBackExtended {
    pl: u8,
    ph: u8,
    m: u8,
    n: u8,
}

impl ESCEnableDisableAutomaticStatusBackExtended {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let pl = data.pop().unwrap_or_default();

        let ph = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        Self {
            pl,
            ph,
            m,
            n
        }
    }
}

impl ESCAction for ESCEnableDisableAutomaticStatusBackExtended {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable/Disable Automatic Status Back Extended\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCExecuteTestPrint {
    pl: u8,
    ph: u8,
    n: u8,
    m: u8,
}

impl ESCExecuteTestPrint {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let pl = data.pop().unwrap_or_default();

        let ph = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        Self {
            pl,
            ph,
            n,
            m
        }
    }
}

impl ESCAction for ESCExecuteTestPrint {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Execute Test Print\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectKanjiCharacterFont {
    pl: u8,
    ph: u8,
    f: u8,
    n: u8,
}

impl ESCSelectKanjiCharacterFont {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let pl = data.pop().unwrap_or_default();

        let ph = data.pop().unwrap_or_default();

        let f = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        Self {
            pl,
            ph,
            f,
            n
        }
    }
}

impl ESCAction for ESCSelectKanjiCharacterFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Kanji Character Font\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectFontForHumanReadableInterpretationHRICharacters {
    count: u8
}

impl ESCSelectFontForHumanReadableInterpretationHRICharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectFontForHumanReadableInterpretationHRICharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Font for Human Readable Interpretation (HRI) Characters\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSelectBarcodeHeight {
    count: u8
}

impl ESCSelectBarcodeHeight {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectBarcodeHeight {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Barcode Height\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCTurnWhiteBlackReversePrintingMode {
    count: u8
}

impl ESCTurnWhiteBlackReversePrintingMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCTurnWhiteBlackReversePrintingMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn White/Black Reverse Printing Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectPrintingPositionOfHRICharacters {
    count: u8
}

impl ESCSelectPrintingPositionOfHRICharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectPrintingPositionOfHRICharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Printing Position Of HRI Characters\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetN360InchLineSpacing {
    count: u8
}

impl ESCSetN360InchLineSpacing {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetN360InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set N 360 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetN60Or72InchLineSpacing {
    count: u8
}

impl ESCSetN60Or72InchLineSpacing {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetN60Or72InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set N 60 Or 72 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelect772InchLineSpacing {}

impl ESCSelect772InchLineSpacing {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect772InchLineSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 7/72 Inch Line Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetHorizontalTabs {
    count: u8
}

impl ESCSetHorizontalTabs {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetHorizontalTabs {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Horizontal Tabs\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetVerticalTabs {
    count: u8
}

impl ESCSetVerticalTabs {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetVerticalTabs {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Vertical Tabs\n") }

    fn text(&self) -> &str { "" }
}






#[derive(Debug)]
struct ESCSetVerticalTabsInVfuChannels {
    count: u8
}

impl ESCSetVerticalTabsInVfuChannels {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSetVerticalTabsInVfuChannels {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Vertical Tabs In VFU Channels\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectVerticalTabChannel {
    count: u8
}

impl ESCSelectVerticalTabChannel {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        Self {
            count: m
        }
    }
}

impl ESCAction for ESCSelectVerticalTabChannel {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Vertical Tab Channel\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetFixedTabIncrement {
    horizontal_tabs: u8,
    vertical_tabs: u8
}

impl ESCSetFixedTabIncrement {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        Self {
            horizontal_tabs: m,
            vertical_tabs: n
        }
    }
}

impl ESCAction for ESCSetFixedTabIncrement {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Fixed Tab Increment\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectJustification {
    count: u8
}

impl ESCSelectJustification {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectJustification {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Justification\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectCharacterSize {
    size: u8
}

impl ESCSelectCharacterSize {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            size: n
        }
    }
}

impl ESCAction for ESCSelectCharacterSize {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Character Size\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCAssignCharacterTable {
    n: u8,
    m: u8,
    d1: u8,
    d2: u8,
    d3: u8
}

impl ESCAssignCharacterTable {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        let d1 = data.pop().unwrap_or_default();

        let d2 = data.pop().unwrap_or_default();

        let d3 = data.pop().unwrap_or_default();

        Self {
            n,
            m,
            d1,
            d2,
            d3
        }
    }
}

impl ESCAction for ESCAssignCharacterTable {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Assign Character Table\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCExecuteMacro {
    r: u8,
    t: u8,
    m: u8,
}

impl ESCExecuteMacro {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let r = data.pop().unwrap_or_default();

        let t = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        Self {
            r,
            t,
            m,
        }
    }
}

impl ESCAction for ESCExecuteMacro {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Execute Macro\n") }

    fn text(&self) -> &str { "" }
}






#[derive(Debug)]
struct ESCSelectCharacterTable {
    count: u8
}

impl ESCSelectCharacterTable {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectCharacterTable {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Character Table\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectAnInternationalCharacterSet {
    count: u8
}

impl ESCSelectAnInternationalCharacterSet {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            count: n
        }
    }
}

impl ESCAction for ESCSelectAnInternationalCharacterSet {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select An International Character Set\n") }

    fn text(&self) -> &str { "" }
}






#[derive(Debug)]
struct ESCDefineUserDefinedCharacters {
    data: Vec<u8>,
}

impl ESCDefineUserDefinedCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        Self {
            data: data.clone()
        }
    }
}

impl ESCAction for ESCDefineUserDefinedCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Define User Defined Characters\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCCopyRomToRam {
    n: u8,
    m: u8
}

impl ESCCopyRomToRam {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        Self {
            n,
            m,
        }
    }
}

impl ESCAction for ESCCopyRomToRam {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Copy ROM To RAM\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectUserDefinedSet {
    set: u8
}

impl ESCSelectUserDefinedSet {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            set: n
        }
    }
}

impl ESCAction for ESCSelectUserDefinedSet {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select User Defined Set\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectLQOrDraft {
    mode: CharacterMode
}

impl ESCSelectLQOrDraft {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        let mode = match n {
            0 | 48 => CharacterMode::Draft,
            1 | 49 => CharacterMode::LQ,
            _ => CharacterMode::Draft
        };

        Self {
            mode
        }
    }
}

impl ESCAction for ESCSelectLQOrDraft {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select NLQ/LQ Or Draft\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectTypeface {
    typeface: u8
}

impl ESCSelectTypeface {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            typeface: n
        }
    }
}

impl ESCAction for ESCSelectTypeface {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Typeface\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectFontByPitchAndPoint {
    m: u8,
    nl: u8,
    nh: u8,
}

impl ESCSelectFontByPitchAndPoint {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            m,
            nl,
            nh
        }
    }
}

impl ESCAction for ESCSelectFontByPitchAndPoint {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Font By Pitch And Point\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetPrintPositionToLineBeginning {
    n: u8,
}

impl ESCSetPrintPositionToLineBeginning {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCSetPrintPositionToLineBeginning {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Set Print Position To Line Beginning: {}\n", self.n) }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSetHorizontalMotionIndex {
    nl: u8,
    nh: u8,
}

impl ESCSetHorizontalMotionIndex {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        Self {
            nl,
            nh
        }
    }
}

impl ESCAction for ESCSetHorizontalMotionIndex {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Set Horizontal Motion Index: {} {}\n", self.nl, self.nh) }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelect105Point10Cpi {}

impl ESCSelect105Point10Cpi {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect105Point10Cpi {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 10/5 Point 10 Cpi\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCSelect105Point12Cpi {}

impl ESCSelect105Point12Cpi {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect105Point12Cpi {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 10/5 Point 12 Cpi\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCSelect105Point15Cpi {}

impl ESCSelect105Point15Cpi {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelect105Point15Cpi {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 10/5 Point 15 Cpi\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurnProportionalModeOnOff {
    space: u8
}

impl ESCTurnProportionalModeOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            space: n
        }
    }
}

impl ESCAction for ESCTurnProportionalModeOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Proportional Mode On/Off\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectCharacterFont {
    space: u8
}

impl ESCSelectCharacterFont {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            space: n
        }
    }
}

impl ESCAction for ESCSelectCharacterFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Character Font\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetIntercharacterSpace {
    space: u8
}

impl ESCSetIntercharacterSpace {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            space: n
        }
    }
}

impl ESCAction for ESCSetIntercharacterSpace {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Intercharacter Space\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetRightSideCharacterSpace {
    space: u8
}

impl ESCSetRightSideCharacterSpace {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            space: n
        }
    }
}

impl ESCAction for ESCSetRightSideCharacterSpace {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Right Side Character Space\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectBoldFont {}

impl ESCSelectBoldFont {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectBoldFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Bold Font\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCCancelBoldFont {}

impl ESCCancelBoldFont {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelBoldFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Bold Font\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectItalicFont {}

impl ESCSelectItalicFont {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectItalicFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Italic Font\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCCancelItalicFont {}

impl ESCCancelItalicFont {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelItalicFont {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Italic Font\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCMasterSelect {
    mode: u8
}

impl ESCMasterSelect {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            mode: n
        }
    }
}

impl ESCAction for ESCMasterSelect {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Master Select\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectPrintMode {
    mode: u8
}

impl ESCSelectPrintMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            mode: n
        }
    }
}

impl ESCAction for ESCSelectPrintMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Print Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectDoubleStrikePrinting {}

impl ESCSelectDoubleStrikePrinting {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectDoubleStrikePrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Double Strike Printing\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCCancelDoubleStrikePrinting {}

impl ESCCancelDoubleStrikePrinting {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelDoubleStrikePrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Double Strike Printing\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurnUnderlineOnOff {
    underline: u8
}

impl ESCTurnUnderlineOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            underline: n
        }
    }
}

impl ESCAction for ESCTurnUnderlineOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Underline On/Off\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCTurnUnderlineOnOffForKanjiCharacters {
    underline: u8
}

impl ESCTurnUnderlineOnOffForKanjiCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            underline: n
        }
    }
}

impl ESCAction for ESCTurnUnderlineOnOffForKanjiCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Underline On/Off for Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectLabelAndBlackMarkControl {
    pl: u8,
    ph: u8,
    f: u8,
}

impl ESCSelectLabelAndBlackMarkControl {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let pl = data.pop().unwrap_or_default();


        let ph = data.pop().unwrap_or_default();


        let f = data.pop().unwrap_or_default();



        Self {
            pl,
            ph,
            f,
        }
    }
}

impl ESCAction for ESCSelectLabelAndBlackMarkControl {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Label and Black Mark Control\n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSelectLineScore {
    nl: u8,
    nh: u8,
    m: u8,
    d1: u8,
    d2: u8
}

impl ESCSelectLineScore {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let m = data.pop().unwrap_or_default();


        let d1 = data.pop().unwrap_or_default();


        let d2 = data.pop().unwrap_or_default();


        Self {
            nl,
            nh,
            m,
            d1,
            d2,
        }
    }
}

impl ESCAction for ESCSelectLineScore {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Line Score\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectSuperscriptSubscriptPrinting {
    mode: u8
}

impl ESCSelectSuperscriptSubscriptPrinting {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            mode: n
        }
    }
}

impl ESCAction for ESCSelectSuperscriptSubscriptPrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Superscript/Subscript Printing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCCancelSuperscriptSubscriptPrinting {}

impl ESCCancelSuperscriptSubscriptPrinting {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelSuperscriptSubscriptPrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Superscript Subscript Printing\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectStandardMode {}

impl ESCSelectStandardMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectStandardMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Standard Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectCharacterStyle {
    style: u8
}

impl ESCSelectCharacterStyle {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            style: n
        }
    }
}

impl ESCAction for ESCSelectCharacterStyle {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Character Style\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectPrintDirectionInPageMode {
    direction: u8
}

impl ESCSelectPrintDirectionInPageMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            direction: n
        }
    }
}

impl ESCAction for ESCSelectPrintDirectionInPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Print Direction In Page Mode\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurnDoubleWidthPrintingOnOff {
    state: u8
}

impl ESCTurnDoubleWidthPrintingOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCTurnDoubleWidthPrintingOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Double Width Printing On/Off\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurnDoubleHeightPrintingOnOff {
    state: u8
}

impl ESCTurnDoubleHeightPrintingOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCTurnDoubleHeightPrintingOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Double Height Printing On/Off\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetPrintingAreaInPageMode {
    xl: u8,
    xh: u8,
    yl: u8,
    yh: u8,
    dxl: u8,
    dxh: u8,
    dyl: u8,
    dyh: u8
}

impl ESCSetPrintingAreaInPageMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let xl = data.pop().unwrap_or_default();

        let xh = data.pop().unwrap_or_default();

        let yl = data.pop().unwrap_or_default();

        let yh = data.pop().unwrap_or_default();

        let dxl = data.pop().unwrap_or_default();

        let dxh = data.pop().unwrap_or_default();

        let dyl = data.pop().unwrap_or_default();

        let dyh = data.pop().unwrap_or_default();

        Self {
            xl,
            xh,
            yl,
            yh,
            dxl,
            dxh,
            dyl,
            dyh
        }
    }
}

impl ESCAction for ESCSetPrintingAreaInPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Printing Area in Page Mode\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCPrintData {
    data: Vec<u8>,
}

impl ESCPrintData {
    pub fn new(data: &mut Vec<u8>) -> Self {
        Self {
            data: data.clone()
        }
    }
}

impl ESCAction for ESCPrintData {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String {
        format!("Print Data: {:?}\n", self.data)
    }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCPrintDataAsCharacters {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCPrintDataAsCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCPrintDataAsCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Print Data As Characters\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnablePrintingOfUpperControlCodes {}

impl ESCEnablePrintingOfUpperControlCodes {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCEnablePrintingOfUpperControlCodes {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable Printing Of Upper Control Codes\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCEnableUpperControlCodes {}

impl ESCEnableUpperControlCodes {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCEnableUpperControlCodes {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable Upper Control Codes\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnablePrintingOfControlCodes {
    state: u8
}

impl ESCEnablePrintingOfControlCodes {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCEnablePrintingOfControlCodes {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable Printing Of Control Codes\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectPrintingOfUpperControlCodes {
    state: u8
}

impl ESCSelectPrintingOfUpperControlCodes {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCSelectPrintingOfUpperControlCodes {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Printing Of Upper Control Codes\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCControlPaperLoadingEjecting {
    state: u8
}

impl ESCControlPaperLoadingEjecting {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCControlPaperLoadingEjecting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Control Paper Loading/Ejecting\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurnUnidirectionalModeOnOff {
    state: u8
}

impl ESCTurnUnidirectionalModeOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCTurnUnidirectionalModeOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn Unidirectional Mode On/Off\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCUnidirectionalModeOneLine {}

impl ESCUnidirectionalModeOneLine {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCUnidirectionalModeOneLine {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Unidirectional Mode One Line\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCDisablePaperOutDetector {}

impl ESCDisablePaperOutDetector {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCDisablePaperOutDetector {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Disable Paper Out Detector\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCEnablePaperOutDetector {}

impl ESCEnablePaperOutDetector {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCEnablePaperOutDetector {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable Paper Out Detector\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectLowSpeedMode {
    state: u8
}

impl ESCSelectLowSpeedMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCSelectLowSpeedMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Low Speed Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectGraphicsMode {
    nl: u8,
    nh: u8,
    m: u8
}

impl ESCSelectGraphicsMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();

        let nh = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();


        Self {
            nl,
            nh,
            m
        }
    }
}

impl ESCAction for ESCSelectGraphicsMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Graphics Mode \n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSelectPaperSensorToOutputPaperEndSignals {
    n: u8
}

impl ESCSelectPaperSensorToOutputPaperEndSignals {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCSelectPaperSensorToOutputPaperEndSignals {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Paper Sensor to Output Paper End Signals\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelectPaperSensorToStopPrinting {
    n: u8
}

impl ESCSelectPaperSensorToStopPrinting {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCSelectPaperSensorToStopPrinting {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Paper Sensor to Stop Printing\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnableDisablePanelButtons {
    n: u8
}

impl ESCEnableDisablePanelButtons {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCEnableDisablePanelButtons {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enable/Disable Panel Buttons\n") }

    fn text(&self) -> &str { "" }
}






#[derive(Debug)]
struct ESCSelectMicroweavePrintMode {
    n: u8
}

impl ESCSelectMicroweavePrintMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();


        Self {
            n,
        }
    }
}

impl ESCAction for ESCSelectMicroweavePrintMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Microweave Print Mode \n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetPeripheralDevice {
    n: u8
}

impl ESCSetPeripheralDevice {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();


        Self {
            n,
        }
    }
}

impl ESCAction for ESCSetPeripheralDevice {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set peripheral device \n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCEnterTiffCompressedMode {
    v: u8,
    h: u8
}

impl ESCEnterTiffCompressedMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let v = data.pop().unwrap_or_default();


        let h = data.pop().unwrap_or_default();

        Self {
            v,
            h
        }
    }
}

impl ESCAction for ESCEnterTiffCompressedMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Enter TIFF Compressed Mode\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCPrintRasterGraphics {
    v: u8,
    h: u8,
    m: u8,
    nl: u8,
    nh: u8,
    k: u8,
    data: Vec<u8>,
}

impl ESCPrintRasterGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let v = data.pop().unwrap_or_default();


        let h = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = data.pop().unwrap_or_default();

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            v,
            h,
            m,
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCPrintRasterGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Print Raster Graphics\n") }

    fn text(&self) -> &str { "" }
}







#[derive(Debug)]
struct ESCSelectBitImage {
    m: u8,
    nl: u8,
    nh: u8,
    columns: u32,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelectBitImage {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let columns = u32::from(nh) * 256 + u32::from(nl);

        let k = match m {
            0 => 1,
            1 => 1,
            2 => 1,
            3 => 1,
            4 => 1,
            6 => 1,
            32 => 3,
            33 => 3,
            38 => 3,
            39 => 3,
            40 => 3,
            71 => 6,
            72 => 6,
            73 => 6,
            _ => 0
        } * columns;

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            m,
            nl,
            nh,
            columns,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelectBitImage {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Select Bit Image \nImage data: {:?}\n", self.data) }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCDefineWindowsBMPGraphicsData {
    data: Vec<u8>
}

impl ESCDefineWindowsBMPGraphicsData {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        // TODO

        Self {
            data: vec![]
        }
    }
}

impl ESCAction for ESCDefineWindowsBMPGraphicsData {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Define Windows BMP Graphics Data \nImage data: {:?}\n", self.data) }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCPrintGraphicsData {
    m: u8,
    n: u8,
}

impl ESCPrintGraphicsData {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let n = data.pop().unwrap_or_default();

        Self {
            m,
            n
        }
    }
}

impl ESCAction for ESCPrintGraphicsData {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("User Defined Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}





/*
https://download4.epson.biz/sec_pubs/pos/reference_en/escpos/gs_lparen_cl_fn68.html
(pL + pH × 256) = 12 – 65535   [When using GS ( L   /   GS 8 L]
(p1 + p2 × 256 + p3 × 65536 + p4 × 16777216) = 12 – 4294967295   [When using GS ( L   /   GS 8 L]
m = 48
fn = 68
a = 48
kc1 = 32 – 126
kc2 = 32 – 126
d = 0 – 255
k = (xl + xh × 256) × (int((yl + yh × 256) + 7) / 8)
b, c, xl, xh, yl, yh: different depending on the printers
 */

/// Graphics data definition for ESC/P graphics commands
///
/// Represents parsed graphics data from ESC/P `GS ( L`, `GS 8 L`, or related commands.
/// This structure contains all the parameters needed to define and transmit graphics data
/// to an ESC/P printer.
///
/// # Fields
///
/// The meaning of fields varies based on the command mode (extended, basic, or normal):
///
/// * `p1`, `p2`, `p3`, `p4` - Parameter bytes (usage depends on mode)
/// * `m` - Mode/function byte
/// * `f` - Function specifier
/// * `k` - Data size calculation result
/// * `w` - Width parameter
/// * `h` - Height parameter
/// * `data` - Raw graphics data bytes
#[derive(Debug)]
pub struct ESCDefineGraphicsData {
    /// First parameter byte
    pub p1: u8,
    /// Second parameter byte
    pub p2: u8,
    /// Third parameter byte (extended mode only)
    pub p3: u8,
    /// Fourth parameter byte (extended mode only)
    pub p4: u8,
    /// Mode byte
    pub m: u8,
    /// Function byte
    pub f: u8,
    /// Calculated data size
    pub k: u32,
    /// Width parameter
    pub w: u32,
    /// Height parameter
    pub h: u32,
    /// Graphics data bytes
    pub data: Vec<u8>
}

impl ESCDefineGraphicsData {
    /// Create a new graphics data structure from raw bytes
    ///
    /// Parses the input data according to the specified mode flags.
    ///
    /// # Arguments
    ///
    /// * `data` - Mutable reference to byte vector (will be consumed/modified)
    /// * `is_extended` - Whether to use extended mode (4 parameter bytes)
    /// * `is_basic` - Whether to use basic mode (no parameter bytes)
    ///
    /// # Returns
    ///
    /// A new `ESCDefineGraphicsData` instance with parsed values.
    pub fn new(data: &mut Vec<u8>, is_extended: bool, is_basic: bool) -> Self {
        data.reverse();

        let (p1, p2, p3, p4) = if is_extended {
            let p1 = data.pop().unwrap_or_default();

            let p2 = data.pop().unwrap_or_default();

            let p3 = data.pop().unwrap_or_default();

            let p4 = data.pop().unwrap_or_default();

            (p1, p2, p3, p4)
        }
        else if is_basic {
            /* No additional */
            (0, 0, 0, 0)
        }
        else {
            let pl = data.pop().unwrap_or_default();

            let ph = data.pop().unwrap_or_default();

            (pl, ph, 0, 0)
        };

        let m = data.pop().unwrap_or_default();

        let f = data.pop().unwrap_or_default();

        let mut w: u32 = 0;
        let mut h: u32 = 0;

        let mut k: u32 = 0;

        let mut instruction_data = vec![];

        if m == 48 {
            match f {
                0 | 48 |
                2 | 50 |
                3 | 51 |
                4 | 52 => {
                    // Transmit the NV graphics memory capacity
                    // Print the graphics data in the print buffer
                    // Transmit the remaining capacity of the NV graphics memory
                    // Transmit the remaining capacity of the download graphics memory
                }
                1 | 49 | 85 => {
                    // Set the reference standard dot density for graphics
                    // Print the specified download graphics data
                    let x = data.pop().unwrap_or_default();

                    instruction_data.push(x);

                    let y = data.pop().unwrap_or_default();

                    instruction_data.push(y);
                }
                64 | 80 => {
                    // Transmit the key code list for defined NV graphics
                    // Transmit the key code list for defined download graphics
                    let d1 = data.pop().unwrap_or_default();

                    instruction_data.push(d1);

                    let d2 = data.pop().unwrap_or_default();

                    instruction_data.push(d2);
                }
                65 | 81 => {
                    // Delete all NV graphics data
                    // Delete all download graphics data
                    let d1 = data.pop().unwrap_or_default();

                    instruction_data.push(d1);

                    let d2 = data.pop().unwrap_or_default();

                    instruction_data.push(d2);

                    let d3 = data.pop().unwrap_or_default();

                    instruction_data.push(d3);
                }
                66 | 82 => {
                    // Delete the specified NV graphics data
                    // Delete the specified download graphics data
                    let kc1 = data.pop().unwrap_or_default();

                    instruction_data.push(kc1);

                    let kc2 = data.pop().unwrap_or_default();

                    instruction_data.push(kc2);
                }
                67 | 83 => {
                    // Define the NV graphics data (raster format)
                    // Define the download graphics data (raster format)
                    let _a = data.pop().unwrap_or_default();

                    let _kc1 = data.pop().unwrap_or_default();

                    let _kc2 = data.pop().unwrap_or_default();

                    let b = data.pop().unwrap_or_default();

                    let xl = data.pop().unwrap_or_default();

                    let xh = data.pop().unwrap_or_default();

                    let yl = data.pop().unwrap_or_default();

                    let yh = data.pop().unwrap_or_default();

                    w = u32::from(xl) + u32::from(xh) * 256;
                    h = u32::from(yl) + u32::from(yh) * 256;

                    k = ((u32::from(xl) + u32::from(xh) * 256 + 7) / 8) * (u32::from(yl) + u32::from(yh) * 256);

                    for _ in 0..b {
                        let c = data.pop().unwrap_or_default();

                        instruction_data.push(c);

                        for _ in 0..k {
                            let d = data.pop().unwrap_or_default();

                            instruction_data.push(d);
                        }
                    }
                }
                68 | 84 => {
                    // Define the NV graphics data (column format)
                    // Define the download graphics data (column format)
                    let _a = data.pop().unwrap_or_default();

                    let _kc1 = data.pop().unwrap_or_default();

                    let _kc2 = data.pop().unwrap_or_default();

                    let b = data.pop().unwrap_or_default();

                    let xl = data.pop().unwrap_or_default();

                    let xh = data.pop().unwrap_or_default();

                    let yl = data.pop().unwrap_or_default();

                    let yh = data.pop().unwrap_or_default();

                    w = u32::from(xl) + u32::from(xh) * 256;
                    h = u32::from(yl) + u32::from(yh) * 256;

                    k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256 + 7) / 8);

                    for _ in 0..b {
                        let c = data.pop().unwrap_or_default();

                        instruction_data.push(c);

                        for _ in 0..k {
                            let d = data.pop().unwrap_or_default();

                            instruction_data.push(d);
                        }
                    }
                }
                69 => { // Print the specified NV graphics data
                    let kc1 = data.pop().unwrap_or_default();

                    instruction_data.push(kc1);

                    let kc2 = data.pop().unwrap_or_default();

                    instruction_data.push(kc2);

                    let x = data.pop().unwrap_or_default();

                    instruction_data.push(x);

                    let y = data.pop().unwrap_or_default();

                    instruction_data.push(y);
                }
                112 => {
                    // Store the graphics data in the print buffer (raster format)
                    let _a = data.pop().unwrap_or_default();

                    let _bx = data.pop().unwrap_or_default();

                    let _by = data.pop().unwrap_or_default();

                    let _c = data.pop().unwrap_or_default();

                    let xl = data.pop().unwrap_or_default();

                    let xh = data.pop().unwrap_or_default();

                    let yl = data.pop().unwrap_or_default();

                    let yh = data.pop().unwrap_or_default();

                    w = u32::from(xl) + u32::from(xh) * 256;
                    h = u32::from(yl) + u32::from(yh) * 256;

                    k = ((u32::from(xl) + u32::from(xh) * 256 + 7) / 8) * (u32::from(yl) + u32::from(yh) * 256);

                    for _ in 0..k {
                        let d = data.pop().unwrap_or_default();

                        instruction_data.push(d);
                    }
                }
                113 => {
                    // Store the graphics data in the print buffer (column format)
                    let _a = data.pop().unwrap_or_default();

                    let _bx = data.pop().unwrap_or_default();

                    let _by = data.pop().unwrap_or_default();

                    let _c = data.pop().unwrap_or_default();

                    let xl = data.pop().unwrap_or_default();

                    let xh = data.pop().unwrap_or_default();

                    let yl = data.pop().unwrap_or_default();

                    let yh = data.pop().unwrap_or_default();

                    w = u32::from(xl) + u32::from(xh) * 256;
                    h = u32::from(yl) + u32::from(yh) * 256;

                    k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256 + 7) / 8);

                    for _ in 0..k {
                        let d = data.pop().unwrap_or_default();

                        instruction_data.push(d);
                    }
                }
                _ => {}
            }
        }
        else if m == 9 {
            let n = f;

            for _ in 0..n {
                let xl = data.pop().unwrap_or_default();

                let xh = data.pop().unwrap_or_default();

                let yl = data.pop().unwrap_or_default();

                let yh = data.pop().unwrap_or_default();

                w += (u32::from(xl) + u32::from(xh) * 256) * 8;
                h += (u32::from(yl) + u32::from(yh) * 256) * 8;
                let k = (u32::from(xl) + u32::from(xh) * 256) * ((u32::from(yl) + u32::from(yh) * 256) * 8);

                for _ in 0..k {
                    let d = data.pop().unwrap_or_default();

                    instruction_data.push(d);
                }
            }
        }
        else if m == 10 {
            let x = data.pop().unwrap_or_default();

            w = u32::from(x) * 8;

            let y = data.pop().unwrap_or_default();

            h = u32::from(y) * 8;

            k = u32::from(x) * u32::from(y);

            for _ in 0..k {
                let d = data.pop().unwrap_or_default();

                instruction_data.push(d);
            }
        }
        else if m == 11 {
            let mm = data.pop().unwrap_or_default();

            let xs = match mm {
                0 | 48 => 1,
                1 | 49 => 2,
                2 | 50 => 1,
                3| 51 => 2,
                _ => 1
            };

            let ys = match mm {
                0 | 48 => 1,
                1 | 49 => 1,
                2 | 50 => 2,
                3| 51 => 2,
                _ => 1
            };

            let xl = data.pop().unwrap_or_default();

            let xh = data.pop().unwrap_or_default();

            let yl = data.pop().unwrap_or_default();

            let yh = data.pop().unwrap_or_default();

            w = ((u32::from(xl) + u32::from(xh) * 256) * xs) * 8;
            h = ((u32::from(yl) + u32::from(yh) * 256) * ys) * 8;
            k = ((u32::from(xl) + u32::from(xh) * 256) * xs) * ((u32::from(yl) + u32::from(yh) * 256) * ys);

            for _ in 0..k {
                let d = data.pop().unwrap_or_default();

                instruction_data.push(d);
            }
        }
        

        Self {
            p1,
            p2,
            p3,
            p4,
            m,
            f,
            k,
            w,
            h,
            data: instruction_data,
        }
    }
}

impl ESCAction for ESCDefineGraphicsData {
    fn get_data(&self) -> Vec<u8> { self.data.clone() }

    fn debug(&self) -> String { format!("Define Graphics Data Function {} - length {} - data: {:?} \n", self.f, self.k, self.data) }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCUserDefinedKanjiCharacters {
    c1: u8,
    c2: u8,
    data: Vec<u8>
}

impl ESCUserDefinedKanjiCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let c1 = data.pop().unwrap_or_default();

        let c2 = data.pop().unwrap_or_default();

        let mut instruction_data = vec![];
        let k = u32::try_from(32).unwrap();

        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }


        Self {
            c1,
            c2,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCUserDefinedKanjiCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("User Defined Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSetKanjiCharacterSpacing {
    n1: u8,
    n2: u8,
}

impl ESCSetKanjiCharacterSpacing {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n1 = data.pop().unwrap_or_default();

        let n2 = data.pop().unwrap_or_default();

        Self {
            n1,
            n2,
        }
    }
}

impl ESCAction for ESCSetKanjiCharacterSpacing {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Kanji Character Spacing\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCCancelUserDefinedKanjiCharacters {
    c1: u8,
    c2: u8,
}

impl ESCCancelUserDefinedKanjiCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let c1 = data.pop().unwrap_or_default();

        let c2 = data.pop().unwrap_or_default();

        Self {
            c1,
            c2,
        }
    }
}

impl ESCAction for ESCCancelUserDefinedKanjiCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel User Defined Kanji Characters\n") }

    fn text(&self) -> &str { "" }
}







#[derive(Debug)]
struct ESCPrintBarcode {
    m: u8,
    n: u8,
    data: Vec<u8>
}

impl ESCPrintBarcode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let n = {
            if m >= 65 {
                data.pop().unwrap_or_default()
            }
            else {
                0
            }
        };


        let mut instruction_data = vec![];
        let k = if n > 0 { n } else { 255 };

        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    if n == 0
                        && c == 0 { break; }

                    instruction_data.push(c);
                }
            };
        }

        Self {
            m,
            n,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCPrintBarcode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Print Barcode: {:?} \n", self.data) }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCReassignBitImageMode {
    n: u8,
    m: u8
}

impl ESCReassignBitImageMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();


        Self {
            n,
            m
        }
    }
}

impl ESCAction for ESCReassignBitImageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Reassign Bit Image Mode \n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCCancelUserDefinedCharacters {
    n: u8
}

impl ESCCancelUserDefinedCharacters {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            n
        }
    }
}

impl ESCAction for ESCCancelUserDefinedCharacters {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel User Defined Characters \n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelect60DpiGraphics {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelect60DpiGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelect60DpiGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 60 DPI Graphics \n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelect120DpiGraphics {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelect120DpiGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelect120DpiGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 120 DPI Graphics \n") }

    fn text(&self) -> &str { "" }
}





#[derive(Debug)]
struct ESCSelect120DpiDoubleSpeedGraphics {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelect120DpiDoubleSpeedGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelect120DpiDoubleSpeedGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 120 DPI Double Speed Graphics \n") }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCSelect240DpiGraphics {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelect240DpiGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelect240DpiGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 240 DPI Graphics \n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelect60120Dpi9PinGraphics {
    nl: u8,
    nh: u8,
    k: u32,
    data: Vec<u8>,
}

impl ESCSelect60120Dpi9PinGraphics {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = u32::from(nh) * 256 + u32::from(nl);

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCSelect60120Dpi9PinGraphics {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select 60/120 DPI 9-Pin Graphics \n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCBarCodeSetupAndPrint {
    nl: u8,
    nh: u8,
    k: u8,
    m: u8,
    s: u8,
    v1: u8,
    v2: u8,
    c: u8,
    len: u8,
    data: Vec<u8>,
}

impl ESCBarCodeSetupAndPrint {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let nl = data.pop().unwrap_or_default();


        let nh = data.pop().unwrap_or_default();


        let k = data.pop().unwrap_or_default();


        let m = data.pop().unwrap_or_default();


        let s = data.pop().unwrap_or_default();


        let v1 = data.pop().unwrap_or_default();


        let v2 = data.pop().unwrap_or_default();


        let c = data.pop().unwrap_or_default();


        let len = data.pop().unwrap_or_default();

        let mut instruction_data = vec![];
        for _ in 0..k {
            match data.pop() {
                None => {},
                Some(c) => {
                    instruction_data.push(c);
                }
            };
        }

        Self {
            nl,
            nh,
            k,
            m,
            s,
            v1,
            v2,
            c,
            len,
            data: instruction_data
        }
    }
}

impl ESCAction for ESCBarCodeSetupAndPrint {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Bar Code Setup And Print\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCInitializePrinter {}

impl ESCInitializePrinter {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCInitializePrinter {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Initialize Printer\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectPageMode {}

impl ESCSelectPageMode {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSelectPageMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Page Mode\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCCancelMsbControl {}

impl ESCCancelMsbControl {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCCancelMsbControl {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Cancel Msb Control\n") }

    fn text(&self) -> &str { "" }
}

#[derive(Debug)]
struct ESCSetMsbTo0 {}

impl ESCSetMsbTo0 {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSetMsbTo0 {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Msb To 0\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCSetMsbTo1 {}

impl ESCSetMsbTo1 {
    pub fn new(_data: Vec<u8>) -> Self { Self {} }
}

impl ESCAction for ESCSetMsbTo1 {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Set Msb To 1\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCReversePaperFeed {
    state: u8
}

impl ESCReversePaperFeed {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCReversePaperFeed {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Reverse Paper Feed\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCSelectImmediatePrintMode {
    state: u8
}

impl ESCSelectImmediatePrintMode {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCSelectImmediatePrintMode {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Select Immediate Print Mode\n") }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCPrintAndFeedNLines {
    lines: u8
}

impl ESCPrintAndFeedNLines {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            lines: n
        }
    }
}

impl ESCAction for ESCPrintAndFeedNLines {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Print And Feed {:?} Lines\n", self.lines) }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCTurn90ClockwiseRotationModeOnOff {
    state: u8
}

impl ESCTurn90ClockwiseRotationModeOnOff {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            state: n
        }
    }
}

impl ESCAction for ESCTurn90ClockwiseRotationModeOnOff {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { String::from("Turn 90 degree Clockwise Rotation Mode On/Off\n") }

    fn text(&self) -> &str { "" }
}


#[derive(Debug)]
struct ESCRealTimeStatusTransmission {
    action: u8
}

impl ESCRealTimeStatusTransmission {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        /*
        n=1 : Transmit printer status
        n=2 : Transmit off-line status
        n=3 : Transmit error status
        n=4 : Transmit paper roll sensor status
        */

        Self {
            action: n
        }
    }
}

impl ESCAction for ESCRealTimeStatusTransmission {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Real Time Status Transmission: {:?}\n", self.action) }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCRealTimeRequestToPrinter {
    action: u8
}

impl ESCRealTimeRequestToPrinter {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let n = data.pop().unwrap_or_default();

        Self {
            action: n
        }
    }
}

impl ESCAction for ESCRealTimeRequestToPrinter {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Real Time Request to Printer: {:?}\n", self.action) }

    fn text(&self) -> &str { "" }
}



#[derive(Debug)]
struct ESCRealTimeGeneratePulse {
    pulse_type: u8,
    connector: u8
}

impl ESCRealTimeGeneratePulse {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let _n = data.pop().unwrap_or_default();

        let m = data.pop().unwrap_or_default();

        let t = data.pop().unwrap_or_default();

        Self {
            pulse_type: t,
            connector: m
        }
    }
}

impl ESCAction for ESCRealTimeGeneratePulse {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Real Time Generate Pulse: {:?}\n", self.pulse_type) }

    fn text(&self) -> &str { "" }
}




#[derive(Debug)]
struct ESCGeneratePulse {
    pulse_type_1: u8,
    pulse_type_2: u8,
    connector: u8
}

impl ESCGeneratePulse {
    pub fn new(data: &mut Vec<u8>) -> Self {
        data.reverse();

        let m = data.pop().unwrap_or_default();

        let t1 = data.pop().unwrap_or_default();

        let t2 = data.pop().unwrap_or_default();

        Self {
            pulse_type_1: t1,
            pulse_type_2: t2,
            connector: m
        }
    }
}

impl ESCAction for ESCGeneratePulse {
    fn get_data(&self) -> Vec<u8> { vec![] }

    fn debug(&self) -> String { format!("Generate Pulse: {:?}\n", self.pulse_type_1) }

    fn text(&self) -> &str { "" }
}
