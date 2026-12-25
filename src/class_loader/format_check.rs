//! What is wrong with a class file (JVMS 4.8): the checks of ClassFileParser, in its order and with its
//! messages. The parser itself then trusts the bytes. The classes of the JDK's modules aren't checked.

use std::collections::{HashMap, HashSet};

use color_eyre::eyre::Result;
use color_eyre::Report;

use super::class_file::{check_version, format_error};
use crate::runtime::errors::JavaError;

const ACC_PUBLIC: u16 = 0x0001;
const ACC_PRIVATE: u16 = 0x0002;
const ACC_PROTECTED: u16 = 0x0004;
const ACC_STATIC: u16 = 0x0008;
const ACC_FINAL: u16 = 0x0010;
const ACC_SUPER: u16 = 0x0020;
const ACC_SYNCHRONIZED: u16 = 0x0020;
const ACC_VOLATILE: u16 = 0x0040;
const ACC_BRIDGE: u16 = 0x0040;
const ACC_TRANSIENT: u16 = 0x0080;
const ACC_NATIVE: u16 = 0x0100;
const ACC_INTERFACE: u16 = 0x0200;
const ACC_ABSTRACT: u16 = 0x0400;
const ACC_STRICT: u16 = 0x0800;
const ACC_ANNOTATION: u16 = 0x2000;
const ACC_ENUM: u16 = 0x4000;
const ACC_MODULE: u16 = 0x8000;
const CLASS_MODIFIERS: u16 = 0x7631;
const FIELD_MODIFIERS: u16 = 0x50DF;
const INNER_CLASS_MODIFIERS: u16 = CLASS_MODIFIERS | ACC_PRIVATE | ACC_PROTECTED | ACC_STATIC;

const JAVA_1_5: u16 = 49;
const JAVA_6: u16 = 50;
const JAVA_7: u16 = 51;
const JAVA_8: u16 = 52;
const JAVA_9: u16 = 53;
const JAVA_11: u16 = 55;
const JAVA_16: u16 = 60;
const JAVA_17: u16 = 61;

const MAX_DIMENSIONS: usize = 255;
const MAX_ARGS_SIZE: usize = 255;
const MAX_CODE_SIZE: u32 = 65535;

const INIT: &[u8] = b"<init>";
const CLINIT: &[u8] = b"<clinit>";

/// Who defines the class, and as what.
pub(crate) struct Origin<'a> {
    /// What the class should be called, if that is known.
    pub(crate) name: Option<&'a str>,
    pub(crate) is_hidden: bool,
    /// Verifier::should_verify_for: the boot loader is trusted with most.
    pub(crate) needs_verify: bool,
    pub(crate) definer: &'a mut dyn Definer,
}

/// What the checks need Java code for.
pub(crate) trait Definer {
    /// Character.isJavaIdentifierStart (`is_first`) or isJavaIdentifierPart of a code point, for old class files
    fn is_identifier(&mut self, code: u32, is_first: bool) -> bool;
    /// Loads an interface of the class, as a class of the same loader.
    fn load_interface(&mut self, class: &str, interface: &str) -> Result<()>;
}

/// What the check has found out that the parser has to know.
#[derive(Default)]
pub(crate) struct Findings {
    /// HotSpot forgets the InnerClasses attribute then.
    pub(crate) has_circular_inner_classes: bool,
}

pub(crate) fn check(bytes: &[u8], origin: Origin) -> Result<Findings> {
    let class_name = origin.name.unwrap_or("<Unknown>").to_owned();
    Checker { input: Input(bytes), origin, class_name, major: 0, constants: vec![], bootstrap_methods: 0 }.check()
}

/// ClassFileStream
#[derive(Clone, Copy)]
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn require(&self, len: usize) -> Result<()> { if self.0.len() < len { Err(format_error("Truncated class file")) } else { Ok(()) } }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        self.require(len)?;
        let (taken, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(taken)
    }

    fn u1(&mut self) -> Result<u8> { Ok(self.take(1)?[0]) }
    fn u2(&mut self) -> Result<u16> { self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]])) }
    fn u4(&mut self) -> Result<u32> { self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) }
}

/// The other half of a long or double is `Unusable`, as is number 0.
#[derive(Clone, Copy)]
enum Constant<'a> {
    Unusable,
    Utf8(&'a [u8]),
    Integer,
    Float,
    Long,
    Double,
    Class(u16),
    String(u16),
    Field { class: u16, name_and_type: u16 },
    Method { class: u16, name_and_type: u16 },
    InterfaceMethod { class: u16, name_and_type: u16 },
    NameAndType { name: u16, descriptor: u16 },
    MethodHandle { kind: u8, member: u16 },
    MethodType(u16),
    Dynamic { name_and_type: u16 },
    InvokeDynamic { name_and_type: u16 },
}

impl Constant<'_> {
    fn is_loadable(&self) -> bool {
        matches!(self, Self::Class(_) | Self::String(_) | Self::Integer | Self::Float | Self::Long | Self::Double
            | Self::MethodHandle { .. } | Self::MethodType(_) | Self::Dynamic { .. })
    }
}

/// Which characters a name can have.
#[derive(Clone, Copy, PartialEq)]
enum Legal { Class, Field, Method }

struct Attribute<'a> { name: &'a [u8], len: u32 }

#[derive(Clone, Copy)]
struct InnerClass { inner: u16, outer: u16, name: u16, flags: u16 }

/// An entry of a LocalVariableTable: start, length, name and slot, which have to be unique.
type Variable = (u16, u16, u16, u16);

fn text(symbol: &[u8]) -> String { String::from_utf8_lossy(symbol).into_owned() }
fn is_method_type(descriptor: &[u8]) -> bool { descriptor.first() == Some(&b'(') }

struct Checker<'a, 'o> {
    input: Input<'a>,
    origin: Origin<'o>,
    class_name: String,
    major: u16,
    constants: Vec<Constant<'a>>,
    /// How many the constants need.
    bootstrap_methods: usize,
}

/// guarantee_property: an error that ends in the name of the class file
macro_rules! ensure {
    ($self:ident, $holds:expr, $($message:tt)+) => { if !$holds { return Err($self.error(format_args!($($message)+))); } };
}

impl<'a> Checker<'a, '_> {
    /// classfile_parse_error
    fn error(&self, message: std::fmt::Arguments) -> Report { format_error(format!("{message} in class file {}", self.class_name)) }

    fn illegal_signature(&self, kind: &str, name: &[u8], signature: &[u8]) -> Report {
        format_error(format!("{kind} \"{}\" in class {} has illegal signature \"{}\"", text(name), self.class_name, text(signature)))
    }

    fn needs_verify(&self) -> bool { self.origin.needs_verify }
    fn constant(&self, index: u16) -> Constant<'a> { self.constants.get(index as usize).copied().unwrap_or(Constant::Unusable) }
    fn symbol(&self, index: u16) -> Option<&'a [u8]> { if let Constant::Utf8(symbol) = self.constant(index) { Some(symbol) } else { None } }
    fn class_at(&self, index: u16) -> Option<&'a [u8]> { if let Constant::Class(name) = self.constant(index) { self.symbol(name) } else { None } }

    fn name_and_type(&self, index: u16) -> Option<(u16, u16)> {
        if let Constant::NameAndType { name, descriptor } = self.constant(index) { Some((name, descriptor)) } else { None }
    }

    /// The name and descriptor of a NameAndType that `check_references` has seen.
    fn name_and_descriptor(&self, index: u16) -> Option<(&'a [u8], &'a [u8])> {
        let (name, descriptor) = self.name_and_type(index)?;
        Some((self.symbol(name)?, self.symbol(descriptor)?))
    }

    /// parse_stream
    fn check(mut self) -> Result<Findings> {
        self.input.require(8)?;
        let magic = self.input.u4()?;
        ensure!(self, magic == 0xCAFE_BABE, "Incompatible magic value {magic}");
        let minor = self.input.u2()?;
        self.major = self.input.u2()?;
        check_version(&self.class_name, self.major, minor)?;
        self.input.require(3)?;
        let count = self.input.u2()?;
        ensure!(self, count >= 1, "Illegal constant pool size {count}");
        let bad_constant = self.read_constants(count)?;
        if bad_constant.is_none() {
            self.check_references()?;
            if self.needs_verify() { self.check_names()?; }
        }
        self.input.require(8)?;
        let flags = self.input.u2()? & if self.major >= JAVA_9 { CLASS_MODIFIERS | ACC_MODULE } else { CLASS_MODIFIERS };
        let flags = self.class_modifiers(flags)?;
        if let Some(tag) = bad_constant { return Err(self.error(format_args!("Unknown constant tag {tag}"))); }
        self.check_this_class()?;
        let super_name = self.check_super_class()?;
        self.check_interfaces()?;
        self.check_fields(flags & ACC_INTERFACE != 0)?;
        self.check_methods(flags & ACC_INTERFACE != 0)?;
        let findings = self.check_class_attributes(flags)?;
        if !self.input.0.is_empty() { return Err(format_error(format!("Extra bytes at the end of class file {}", self.class_name))); }
        ensure!(self, flags & ACC_INTERFACE == 0 || super_name.is_none_or(|name| name == b"java/lang/Object"), "Interfaces must have java.lang.Object as superclass");
        Ok(findings)
    }

    /// parse_constant_pool_entries. The result is the tag of a module or package, which classes can't have.
    fn read_constants(&mut self, count: u16) -> Result<Option<u8>> {
        let mut bad_constant = None;
        self.constants.push(Constant::Unusable);
        while self.constants.len() < count as usize {
            let index = self.constants.len();
            let tag = self.input.u1()?;
            // As in HotSpot, with a byte of what follows.
            let len = match tag { 7 | 8 | 16 | 19 | 20 => 2, 15 => 3, 3 | 4 | 9..=12 | 17 | 18 => 4, 5 | 6 => 8, _ => 0 };
            let has_tag = match tag { 15 | 16 | 18 => self.major >= JAVA_7, 17 => self.major >= JAVA_11, _ => true };
            ensure!(self, has_tag, "Class file version does not support constant tag {tag}");
            ensure!(self, !matches!(tag, 5 | 6) || index + 1 < count as usize, "Invalid constant pool entry {index}");
            if len > 0 { self.input.require(len + 1)?; }
            let constant = match tag {
                1 => {
                    let len = self.input.u2()? as usize;
                    self.input.require(len + 1)?;
                    let symbol = self.input.take(len)?;
                    ensure!(self, !self.needs_verify() || is_legal_utf8(symbol, self.major <= 47), "Illegal UTF8 string in constant pool");
                    Constant::Utf8(symbol)
                }
                3 | 4 => { self.input.u4()?; if tag == 3 { Constant::Integer } else { Constant::Float } }
                5 | 6 => {
                    self.input.take(8)?;
                    self.constants.push(if tag == 5 { Constant::Long } else { Constant::Double });
                    Constant::Unusable
                }
                7 => Constant::Class(self.input.u2()?),
                8 => Constant::String(self.input.u2()?),
                9 => Constant::Field { class: self.input.u2()?, name_and_type: self.input.u2()? },
                10 => Constant::Method { class: self.input.u2()?, name_and_type: self.input.u2()? },
                11 => Constant::InterfaceMethod { class: self.input.u2()?, name_and_type: self.input.u2()? },
                12 => Constant::NameAndType { name: self.input.u2()?, descriptor: self.input.u2()? },
                15 => Constant::MethodHandle { kind: self.input.u1()?, member: self.input.u2()? },
                16 => Constant::MethodType(self.input.u2()?),
                17 | 18 => {
                    self.bootstrap_methods = self.bootstrap_methods.max(self.input.u2()? as usize + 1);
                    let name_and_type = self.input.u2()?;
                    if tag == 17 { Constant::Dynamic { name_and_type } } else { Constant::InvokeDynamic { name_and_type } }
                }
                19 | 20 if self.major >= JAVA_9 => {
                    self.input.u2()?;
                    bad_constant.get_or_insert(tag);
                    Constant::Unusable
                }
                _ => return Err(self.error(format_args!("Unknown constant tag {tag}"))),
            };
            self.constants.push(constant);
        }
        Ok(bad_constant)
    }

    /// parse_constant_pool, first pass: the constants that others refer to
    fn check_references(&self) -> Result<()> {
        let symbol = |index: u16| { ensure!(self, self.symbol(index).is_some(), "Invalid constant pool index {index}"); Ok(()) };
        let name_and_type = |index: u16| { ensure!(self, self.name_and_type(index).is_some(), "Invalid constant pool index {index}"); Ok(()) };
        for (index, &constant) in self.constants.iter().enumerate() {
            match constant {
                Constant::Field { class, name_and_type: member } | Constant::Method { class, name_and_type: member }
                | Constant::InterfaceMethod { class, name_and_type: member } if self.needs_verify() => {
                    // Whether that has a name is seen at its own number.
                    ensure!(self, matches!(self.constant(class), Constant::Class(_)), "Invalid constant pool index {class}");
                    name_and_type(member)?;
                }
                Constant::NameAndType { name, descriptor } if self.needs_verify() => { symbol(name)?; symbol(descriptor)?; }
                Constant::Class(name) | Constant::String(name) | Constant::MethodType(name) => symbol(name)?,
                Constant::Dynamic { name_and_type: member } | Constant::InvokeDynamic { name_and_type: member } => name_and_type(member)?,
                Constant::MethodHandle { kind, member } => {
                    ensure!(self, member > 0 && (member as usize) < self.constants.len(), "Invalid constant pool index {member}");
                    let target = self.constant(member);
                    let is_method = matches!(target, Constant::Method { .. });
                    let is_interface_method = matches!(target, Constant::InterfaceMethod { .. });
                    let (fits, what) = match kind {
                        1..=4 => (matches!(target, Constant::Field { .. }), "a field"),
                        5 | 8 => (is_method, "a method"),
                        6 | 7 => (is_method || self.major >= JAVA_8 && is_interface_method, "a method"),
                        9 => (is_interface_method, "an interface method"),
                        _ => return Err(self.error(format_args!("Bad method handle kind at constant pool index {index}"))),
                    };
                    if !fits { return Err(format_error(format!("Invalid constant pool index {member} in class file {} (not {what})", self.class_name))); }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// parse_constant_pool, second pass: names and descriptors
    fn check_names(&mut self) -> Result<()> {
        for index in 1..self.constants.len() {
            match self.constants[index] {
                Constant::Class(name) => self.class_name(self.symbol(name).unwrap_or_default())?,
                Constant::NameAndType { name: name_index, descriptor: descriptor_index } => {
                    let (name, descriptor) = (self.symbol(name_index).unwrap_or_default(), self.symbol(descriptor_index).unwrap_or_default());
                    for (index, symbol) in [(descriptor_index, descriptor), (name_index, name)] {
                        if symbol.is_empty() { return Err(format_error(format!("Illegal zero length constant pool entry at {index} in class {}", self.class_name))); }
                    }
                    if is_method_type(descriptor) {
                        self.method_name(name)?;
                        self.method_signature(name, descriptor)?;
                    } else {
                        self.field_name(name)?;
                        self.field_signature(name, descriptor)?;
                    }
                }
                Constant::Dynamic { name_and_type } => {
                    let (name, descriptor) = self.name_and_descriptor(name_and_type).unwrap_or_default();
                    if is_method_type(descriptor) { return Err(self.illegal_signature("CONSTANT_Dynamic", name, descriptor)); }
                }
                Constant::Field { name_and_type, .. } => {
                    let (name, descriptor) = self.name_and_descriptor(name_and_type).unwrap_or_default();
                    if is_method_type(descriptor) { return Err(self.illegal_signature("Field", name, descriptor)); }
                }
                constant @ (Constant::Method { name_and_type, .. } | Constant::InterfaceMethod { name_and_type, .. } | Constant::InvokeDynamic { name_and_type }) => {
                    let (name, descriptor) = self.name_and_descriptor(name_and_type).unwrap_or_default();
                    if !is_method_type(descriptor) { return Err(self.illegal_signature("Method", name, descriptor)); }
                    if matches!(constant, Constant::Method { .. }) && name.starts_with(b"<") {
                        let name_index = self.name_and_type(name_and_type).unwrap_or_default().0;
                        ensure!(self, name == INIT, "Bad method name at constant pool index {name_index}");
                        if !descriptor.ends_with(b")V") { return Err(self.illegal_signature("Method", name, descriptor)); }
                    }
                }
                Constant::MethodHandle { kind: kind @ 5..=8, member } => {
                    let (Constant::Method { name_and_type, .. } | Constant::InterfaceMethod { name_and_type, .. }) = self.constant(member) else { continue };
                    let name_index = self.name_and_type(name_and_type).unwrap_or_default().0;
                    let is_constructor = self.symbol(name_index) == Some(INIT);
                    ensure!(self, kind != 8 || is_constructor, "Bad constructor name at constant pool index {name_index}");
                    ensure!(self, kind == 8 || !is_constructor, "Bad method name at constant pool index {name_index}");
                }
                Constant::MethodType(descriptor) => { self.method_signature(b"type", self.symbol(descriptor).unwrap_or_default())?; }
                _ => {}
            }
        }
        Ok(())
    }

    fn check_this_class(&mut self) -> Result<()> {
        let index = self.input.u2()?;
        let Some(name) = self.class_at(index) else { return Err(self.error(format_args!("Invalid this class index {index} in constant pool"))) };
        ensure!(self, !self.needs_verify() || !name.starts_with(b"["), "Bad class name");
        if self.origin.is_hidden { return Ok(()); }
        match self.origin.name {
            // The parser reads names as modified UTF-8, and so has `expected` other bytes than `name` for some.
            Some(expected) if super::constant_pool::decode_modified_utf8(name) != expected => Err(JavaError {
                class: "java/lang/NoClassDefFoundError",
                message: format!("{expected} (wrong name: {})", super::constant_pool::decode_modified_utf8(name)),
            }.into()),
            _ => {
                self.class_name = super::constant_pool::decode_modified_utf8(name);
                Ok(())
            }
        }
    }

    /// parse_super_class. None: java.lang.Object has none.
    fn check_super_class(&mut self) -> Result<Option<&'a [u8]>> {
        let index = self.input.u2()?;
        let name = self.class_at(index);
        ensure!(self, if index == 0 { self.class_name == "java/lang/Object" } else { name.is_some() }, "Invalid superclass index {index}");
        ensure!(self, !self.needs_verify() || !name.is_some_and(|name| name.starts_with(b"[")), "Bad superclass name");
        Ok(name)
    }

    fn check_interfaces(&mut self) -> Result<()> {
        let mut names = HashSet::new();
        let mut duplicate = None;
        for _ in 0..self.input.u2()? {
            let index = self.input.u2()?;
            let Some(name) = self.class_at(index) else { return Err(self.error(format_args!("Interface name has bad constant pool index {index}"))) };
            ensure!(self, !name.starts_with(b"["), "Bad interface name");
            self.origin.definer.load_interface(&self.class_name, &super::constant_pool::decode_modified_utf8(name))?;
            if !names.insert(name) { duplicate.get_or_insert(name); }
        }
        let Some(name) = duplicate.filter(|_| self.needs_verify()) else { return Ok(()) };
        Err(self.error(format_args!("Duplicate interface name \"{}\"", text(name))))
    }

    fn check_fields(&mut self, is_interface: bool) -> Result<()> {
        let count = self.input.u2()?;
        let mut names = HashSet::new();
        let mut duplicate = None;
        for _ in 0..count {
            self.input.require(8)?;
            let flags = self.input.u2()? & FIELD_MODIFIERS;
            self.field_modifiers(flags, is_interface)?;
            let index = self.input.u2()?;
            let Some(name) = self.symbol(index) else { return Err(self.error(format_args!("Invalid constant pool index {index} for field name"))) };
            self.field_name(name)?;
            let index = self.input.u2()?;
            let Some(descriptor) = self.symbol(index) else { return Err(self.error(format_args!("Invalid constant pool index {index} for field signature"))) };
            self.field_signature(name, descriptor)?;
            self.check_field_attributes(flags & ACC_STATIC != 0, descriptor)?;
            if !names.insert((name, descriptor)) { duplicate.get_or_insert((name, descriptor)); }
        }
        let Some((name, descriptor)) = duplicate.filter(|_| self.needs_verify()) else { return Ok(()) };
        Err(self.error(format_args!("Duplicate field name \"{}\" with signature \"{}\"", text(name), text(descriptor).replace('/', "."))))
    }

    fn attribute(&mut self, bad_name: impl Fn(u16) -> String) -> Result<Attribute<'a>> {
        self.input.require(6)?;
        let (index, len) = (self.input.u2()?, self.input.u4()?);
        let Some(name) = self.symbol(index) else { return Err(self.error(format_args!("{}", bad_name(index)))) };
        Ok(Attribute { name, len })
    }

    /// parse_generic_signature_attribute
    fn check_signature_index(&mut self) -> Result<()> {
        let index = self.input.u2()?;
        ensure!(self, self.symbol(index).is_some(), "Invalid Signature attribute at constant pool index {index}");
        Ok(())
    }

    /// Of a `place` (a field or method) an attribute that is there once, whose contents don't matter here.
    fn skip_once(&mut self, seen: &mut HashSet<&'a [u8]>, attribute: &Attribute<'a>, place: &str) -> Result<()> {
        let is_known = attribute.name.starts_with(b"Runtime") && attribute.name.ends_with(b"Annotations");
        ensure!(self, !is_known || seen.insert(attribute.name), "Multiple {} attributes{place}", text(attribute.name));
        self.input.take(attribute.len as usize).map(|_| ())
    }

    fn check_field_attributes(&mut self, is_static: bool, descriptor: &[u8]) -> Result<()> {
        let mut seen = HashSet::new();
        for _ in 0..self.input.u2()? {
            let attribute = self.attribute(|index| format!("Invalid field attribute index {index}"))?;
            let len = attribute.len;
            match attribute.name {
                b"ConstantValue" if is_static => {
                    ensure!(self, seen.insert(attribute.name), "Duplicate ConstantValue attribute");
                    ensure!(self, len == 2, "Invalid ConstantValue field attribute length {len}");
                    let index = self.input.u2()?;
                    if self.needs_verify() { self.constant_value(index, descriptor)?; }
                }
                b"Synthetic" | b"Deprecated" => ensure!(self, len == 0, "Invalid {} field attribute length {len}", text(attribute.name)),
                _ if self.major < JAVA_1_5 => { self.input.take(len as usize)?; }
                b"Signature" => {
                    ensure!(self, seen.insert(attribute.name), "Multiple Signature attributes for field");
                    ensure!(self, len == 2, "Wrong size {len} for field's Signature attribute");
                    self.check_signature_index()?;
                }
                _ => self.skip_once(&mut seen, &attribute, " for field")?,
            }
        }
        Ok(())
    }

    /// verify_constantvalue
    fn constant_value(&self, index: u16, descriptor: &[u8]) -> Result<()> {
        ensure!(self, index > 0 && (index as usize) < self.constants.len(), "Bad initial value index {index} in ConstantValue attribute");
        let value = self.constant(index);
        let fits = match descriptor.first() {
            Some(b'J') => matches!(value, Constant::Long),
            Some(b'F') => matches!(value, Constant::Float),
            Some(b'D') => matches!(value, Constant::Double),
            Some(b'B' | b'C' | b'S' | b'Z' | b'I') => matches!(value, Constant::Integer),
            Some(b'L') => {
                ensure!(self, descriptor == b"Ljava/lang/String;" && matches!(value, Constant::String(_)), "Bad string initial value");
                true
            }
            _ => return Err(self.error(format_args!("Unable to set initial value {index}"))),
        };
        ensure!(self, fits, "Inconsistent constant value type");
        Ok(())
    }

    fn check_methods(&mut self, is_interface: bool) -> Result<()> {
        let count = self.input.u2()?;
        let mut names = HashSet::new();
        let mut duplicate = None;
        for _ in 0..count {
            let method = self.check_method(is_interface)?;
            if !names.insert(method) { duplicate.get_or_insert(method); }
        }
        let Some((name, descriptor)) = duplicate.filter(|_| self.needs_verify()) else { return Ok(()) };
        Err(self.error(format_args!("Duplicate method name \"{}\" with signature \"{}\"", text(name), text(descriptor).replace('/', "."))))
    }

    /// parse_method
    fn check_method(&mut self, is_interface: bool) -> Result<(&'a [u8], &'a [u8])> {
        self.input.require(8)?;
        let mut flags = self.input.u2()?;
        let index = self.input.u2()?;
        let Some(name) = self.symbol(index) else { return Err(self.error(format_args!("Illegal constant pool index {index} for method name"))) };
        self.method_name(name)?;
        let index = self.input.u2()?;
        let Some(descriptor) = self.symbol(index) else { return Err(self.error(format_args!("Illegal constant pool index {index} for method signature"))) };
        if name == CLINIT {
            if self.major < JAVA_7 {
                flags = ACC_STATIC;
            } else {
                ensure!(self, flags & ACC_STATIC != 0, "Method <clinit> is not static");
                flags &= ACC_STATIC | if self.major <= JAVA_16 { ACC_STRICT } else { 0 };
            }
        } else {
            self.method_modifiers(flags, is_interface, name)?;
        }
        if name == INIT && is_interface { return Err(format_error(format!("Interface cannot have a method named <init>, class file {}", self.class_name))); }
        let mut args_size = 0;
        if self.needs_verify() {
            // verify_legal_name_with_signature
            let is_illegal = name == CLINIT && descriptor != b"()V" && self.major >= JAVA_7 || name.starts_with(b"<") && descriptor.last().is_some_and(|&c| c != b'V');
            if is_illegal { return Err(self.illegal_signature("Method", name, descriptor)); }
            args_size = usize::from(flags & ACC_STATIC == 0) + self.method_signature(name, descriptor)?;
            ensure!(self, args_size <= MAX_ARGS_SIZE, "Too many arguments in method signature");
        }
        let has_no_code = flags & (ACC_NATIVE | ACC_ABSTRACT) != 0;
        let mut seen = HashSet::new();
        let mut variables = Variables::default();
        for _ in 0..self.input.u2()? {
            let attribute = self.attribute(|index| format!("Invalid method attribute name index {index}"))?;
            let len = attribute.len;
            match attribute.name {
                b"Code" => {
                    ensure!(self, !self.needs_verify() || !has_no_code, "Code attribute in native or abstract methods");
                    ensure!(self, seen.insert(attribute.name), "Multiple Code attributes");
                    self.check_code(len, args_size, &mut variables)?;
                }
                b"Exceptions" => {
                    ensure!(self, seen.insert(attribute.name), "Multiple Exceptions attributes");
                    let count = self.input.u2()?;
                    let mut exceptions = Input(self.input.take(2 * count as usize)?);
                    if !self.needs_verify() { continue; }
                    for _ in 0..count {
                        let index = exceptions.u2()?;
                        ensure!(self, self.class_at(index).is_some(), "Exception name has bad type at constant pool {index}");
                    }
                    ensure!(self, len == 2 + 2 * u32::from(count), "Exceptions attribute has wrong length");
                }
                b"MethodParameters" => {
                    ensure!(self, seen.insert(attribute.name), "Multiple MethodParameters attributes");
                    let count = self.input.u1()?;
                    if len != 4 * u32::from(count) + 1 { return Err(format_error(format!("Invalid MethodParameters method attribute length {len} in class file"))); }
                    self.input.take(4 * count as usize)?;
                }
                b"Synthetic" | b"Deprecated" => ensure!(self, len == 0, "Invalid {} method attribute length {len}", text(attribute.name)),
                _ if self.major < JAVA_1_5 => { self.input.take(len as usize)?; }
                b"Signature" => {
                    ensure!(self, seen.insert(attribute.name), "Multiple Signature attributes for method");
                    ensure!(self, len == 2, "Invalid Signature attribute length {len}");
                    self.check_signature_index()?;
                }
                b"AnnotationDefault" => {
                    ensure!(self, seen.insert(attribute.name), "Multiple AnnotationDefault attributes for method");
                    self.input.take(len as usize)?;
                }
                _ => self.skip_once(&mut seen, &attribute, " for method")?,
            }
        }
        if self.needs_verify() {
            ensure!(self, has_no_code || seen.contains(&b"Code"[..]), "Absent Code attribute in method that is not native or abstract");
            self.check_variables(&variables)?;
        }
        Ok((name, descriptor))
    }

    fn check_code(&mut self, attribute_len: u32, args_size: usize, variables: &mut Variables) -> Result<()> {
        self.input.require(8)?;
        let _max_stack = self.input.u2()?;
        let max_locals = self.input.u2()?;
        let code_len = self.input.u4()?;
        if self.needs_verify() {
            ensure!(self, args_size <= max_locals as usize, "Arguments can't fit into locals");
            ensure!(self, code_len > 0 && code_len <= MAX_CODE_SIZE, "Invalid method Code length {code_len}");
        }
        self.input.take(code_len as usize)?;
        let handlers = self.input.u2()?;
        let mut table = Input(self.input.take(8 * handlers as usize)?);
        for _ in 0..if self.needs_verify() { handlers } else { 0 } {
            let [start, end, handler, catch_type] = [table.u2()?, table.u2()?, table.u2()?, table.u2()?];
            ensure!(self, start < end && u32::from(end) <= code_len, "Illegal exception table range");
            ensure!(self, u32::from(handler) < code_len, "Illegal exception table handler");
            ensure!(self, catch_type == 0 || self.class_at(catch_type).is_some(), "Catch type in exception table has bad constant type");
        }
        let mut len = code_len.wrapping_add(12 + 8 * u32::from(handlers));
        let mut has_stack_map = false;
        for _ in 0..self.input.u2()? {
            let attribute = self.attribute(|index| format!("Invalid code attribute name index {index}"))?;
            len = len.wrapping_add(6).wrapping_add(attribute.len);
            match attribute.name {
                b"LineNumberTable" => {
                    let count = self.input.u2()?;
                    ensure!(self, attribute.len == 2 + 4 * u32::from(count), "LineNumberTable attribute has wrong length");
                    self.input.require(4 * count as usize)?;
                    for _ in 0..count {
                        let (pc, _line) = (self.input.u2()?, self.input.u2()?);
                        ensure!(self, u32::from(pc) < code_len, "Invalid pc in LineNumberTable");
                    }
                }
                b"LocalVariableTable" => self.check_variable_table(&attribute, code_len, max_locals, &mut variables.table)?,
                b"LocalVariableTypeTable" if self.major >= JAVA_1_5 => self.check_variable_table(&attribute, code_len, max_locals, &mut variables.types)?,
                b"StackMapTable" if self.major >= JAVA_6 => {
                    ensure!(self, !std::mem::replace(&mut has_stack_map, true), "Multiple StackMapTable attributes");
                    self.input.take(attribute.len as usize)?;
                }
                _ => { self.input.take(attribute.len as usize)?; }
            }
        }
        ensure!(self, !self.needs_verify() || attribute_len == len, "Code segment has wrong length");
        Ok(())
    }

    /// parse_localvariable_table
    fn check_variable_table(&mut self, attribute: &Attribute, code_len: u32, max_locals: u16, variables: &mut Vec<Variable>) -> Result<()> {
        let table = text(attribute.name);
        let count = self.input.u2()?;
        ensure!(self, !self.needs_verify() || attribute.len == 2 + 10 * u32::from(count), "{table} has wrong length");
        let mut entries = Input(self.input.take(10 * count as usize)?);
        if !self.needs_verify() { return Ok(()); }
        for _ in 0..count {
            let [start, len, name_index, descriptor_index, slot] = [entries.u2()?, entries.u2()?, entries.u2()?, entries.u2()?, entries.u2()?];
            ensure!(self, u32::from(start) < code_len, "Invalid start_pc {start} in {table}");
            ensure!(self, u32::from(start) + u32::from(len) <= code_len, "Invalid length {len} in {table}");
            let Some(name) = self.symbol(name_index) else { return Err(self.error(format_args!("Name index {name_index} in {table} has bad constant type"))) };
            let Some(descriptor) = self.symbol(descriptor_index) else { return Err(self.error(format_args!("Signature index {descriptor_index} in {table} has bad constant type"))) };
            self.field_name(name)?;
            let has_descriptor = attribute.name == b"LocalVariableTable";
            if has_descriptor { self.field_signature(name, descriptor)?; }
            let last_slot = u32::from(slot) + u32::from(has_descriptor && matches!(descriptor, b"J" | b"D"));
            ensure!(self, last_slot < u32::from(max_locals), "Invalid index {slot} in {table}");
            variables.push((start, len, name_index, slot));
        }
        Ok(())
    }

    /// copy_localvariable_table
    fn check_variables(&self, variables: &Variables) -> Result<()> {
        if variables.table.is_empty() { return Ok(()); }
        let name = |variable: &Variable| text(self.symbol(variable.2).unwrap_or_default());
        let mut has_type = HashMap::new();
        for variable in &variables.table {
            let is_new = has_type.insert(variable, false).is_none();
            ensure!(self, is_new || self.major < JAVA_1_5, "Duplicated LocalVariableTable attribute entry for '{}'", name(variable));
        }
        for variable in &variables.types {
            match has_type.get_mut(variable) {
                None => return Err(format_error(format!("LVTT entry for '{}' in class file {} does not match any LVT entry", name(variable), self.class_name))),
                Some(has_type) => ensure!(self, !std::mem::replace(has_type, true), "Duplicated LocalVariableTypeTable attribute entry for '{}'", name(variable)),
            }
        }
        Ok(())
    }

    /// parse_classfile_attributes
    fn check_class_attributes(&mut self, class_flags: u16) -> Result<Findings> {
        let mut seen = HashSet::new();
        // Those that HotSpot reads after all others.
        let (mut inner_classes, mut nest_members, mut record, mut permitted) = (None, None, None, None);
        let mut has_bootstrap_methods = false;
        for _ in 0..self.input.u2()? {
            let attribute = self.attribute(|index| format!("Attribute name has bad constant pool index {index}"))?;
            let (name, len) = (attribute.name, attribute.len);
            let known_since = match name {
                b"SourceFile" | b"SourceDebugExtension" | b"InnerClasses" | b"Synthetic" | b"Deprecated" => 0,
                b"Signature" | b"EnclosingMethod" => JAVA_1_5,
                b"BootstrapMethods" => JAVA_7,
                b"NestMembers" | b"NestHost" => JAVA_11,
                b"Record" => JAVA_16,
                b"PermittedSubclasses" => JAVA_17,
                _ if self.major >= JAVA_1_5 => { self.skip_once(&mut seen, &attribute, "")?; continue; }
                _ => u16::MAX,
            };
            if self.major < known_since { self.input.take(len as usize)?; continue; }
            if matches!(name, b"Synthetic" | b"Deprecated") {
                ensure!(self, len == 0, "Invalid {} classfile attribute length {len}", text(name));
                continue;
            }
            ensure!(self, name != b"SourceFile" || !self.needs_verify() || len == 2, "Wrong SourceFile attribute length");
            ensure!(self, seen.insert(name), "Multiple {} attributes", text(name));
            let at = self.input;
            match name {
                b"SourceFile" => {
                    let index = self.input.u2()?;
                    ensure!(self, self.symbol(index).is_some(), "Invalid SourceFile attribute at constant pool index {index}");
                    continue;
                }
                b"Signature" => {
                    ensure!(self, len == 2, "Wrong Signature attribute length {len}");
                    let index = self.input.u2()?;
                    ensure!(self, self.symbol(index).is_some(), "Invalid constant pool index {index} in Signature attribute");
                    continue;
                }
                b"EnclosingMethod" => {
                    ensure!(self, len == 4, "Wrong EnclosingMethod attribute length {len}");
                    let (class, method) = (self.input.u2()?, self.input.u2()?);
                    ensure!(self, class != 0, "Invalid class index in EnclosingMethod attribute");
                    ensure!(self, self.class_at(class).is_some(), "Invalid or out-of-bounds class index in EnclosingMethod attribute");
                    ensure!(self, method == 0 || self.name_and_type(method).is_some(), "Invalid or out-of-bounds method index in EnclosingMethod attribute");
                    continue;
                }
                b"BootstrapMethods" => {
                    has_bootstrap_methods = true;
                    self.check_bootstrap_methods(len)?;
                    continue;
                }
                b"NestHost" => {
                    ensure!(self, nest_members.is_none(), "Conflicting NestMembers and NestHost attributes");
                    ensure!(self, !self.needs_verify() || len == 2, "Wrong NestHost attribute length");
                    let index = self.input.u2()?;
                    ensure!(self, self.class_at(index).is_some(), "Nest-host class_info_index {index} has bad constant type");
                    continue;
                }
                b"NestMembers" => {
                    ensure!(self, !seen.contains(&b"NestHost"[..]), "Conflicting NestHost and NestMembers attributes");
                    nest_members = Some((at, len));
                }
                b"PermittedSubclasses" => {
                    if class_flags & ACC_FINAL != 0 { return Err(format_error(format!("PermittedSubclasses attribute in final class file {}", self.class_name))); }
                    permitted = Some((at, len));
                }
                b"InnerClasses" => inner_classes = Some((at, len)),
                b"Record" => record = Some((at, len)),
                _ => {}
            }
            self.input.take(len as usize)?;
        }
        let end = self.input;
        let mut findings = Findings::default();
        if let Some((at, len)) = inner_classes {
            self.input = at;
            findings.has_circular_inner_classes = self.check_inner_classes(len)?;
        }
        if let Some((at, len)) = nest_members { self.check_class_list(at, len, "Nest member", "NestMembers")?; }
        if let Some((at, len)) = record {
            self.input = at;
            self.check_record(len)?;
        }
        if let Some((at, len)) = permitted { self.check_class_list(at, len, "Permitted subclass", "PermittedSubclasses")?; }
        ensure!(self, self.bootstrap_methods == 0 || has_bootstrap_methods, "Missing BootstrapMethods attribute");
        self.input = end;
        Ok(findings)
    }

    /// parse_classfile_bootstrap_methods_attribute
    fn check_bootstrap_methods(&mut self, len: u32) -> Result<()> {
        ensure!(self, len >= 2, "Invalid BootstrapMethods attribute length {len}");
        self.input.require(len as usize)?;
        let end = self.input.0.len() - len as usize;
        let count = self.input.u2()?;
        ensure!(self, self.bootstrap_methods <= count as usize, "Short length on BootstrapMethods");
        let mut room = (len as usize - 2) / 2;
        for _ in 0..count {
            self.input.require(4)?;
            let (method, arguments) = (self.input.u2()?, self.input.u2()?);
            ensure!(self, matches!(self.constant(method), Constant::MethodHandle { .. }), "bootstrap_method_index {method} has bad constant type");
            ensure!(self, 2 + arguments as usize <= room, "Invalid BootstrapMethods num_bootstrap_methods or num_bootstrap_arguments value");
            room -= 2 + arguments as usize;
            for _ in 0..arguments {
                let argument = self.input.u2()?;
                ensure!(self, self.constant(argument).is_loadable(), "argument_index {argument} has bad constant type");
            }
        }
        ensure!(self, self.input.0.len() == end, "Bad length on BootstrapMethods");
        Ok(())
    }

    /// parse_classfile_nest_members_attribute, parse_classfile_permitted_subclasses_attribute
    fn check_class_list(&self, mut input: Input, len: u32, what: &str, attribute: &str) -> Result<()> {
        let count = input.u2()?;
        input.require(2 * count as usize)?;
        for _ in 0..count {
            let index = input.u2()?;
            ensure!(self, self.class_at(index).is_some(), "{what} class_info_index {index} has bad constant type");
        }
        ensure!(self, !self.needs_verify() || len == 2 + 2 * u32::from(count), "Wrong {attribute} attribute length");
        Ok(())
    }

    /// parse_classfile_inner_classes_attribute. The result: whether a class is in itself.
    fn check_inner_classes(&mut self, len: u32) -> Result<bool> {
        let count = self.input.u2()?;
        self.input.require(8 * count as usize)?;
        let mut classes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let [inner, outer, name, flags] = [self.input.u2()?, self.input.u2()?, self.input.u2()?, self.input.u2()?];
            ensure!(self, self.class_at(inner).is_some(), "inner_class_info_index {inner} has bad constant type");
            let outer_name = self.class_at(outer);
            ensure!(self, outer == 0 || outer_name.is_some(), "outer_class_info_index {outer} has bad constant type");
            ensure!(self, !outer_name.is_some_and(|name| name.starts_with(b"[")), "Outer class is an array class");
            ensure!(self, name == 0 || self.symbol(name).is_some(), "inner_name_index {name} has bad constant type");
            ensure!(self, !self.needs_verify() || inner != outer, "Class is both outer and inner class");
            let flags = self.class_modifiers(flags & if self.major >= JAVA_9 { INNER_CLASS_MODIFIERS | ACC_MODULE } else { INNER_CLASS_MODIFIERS })?;
            classes.push(InnerClass { inner, outer, name, flags });
        }
        if !self.needs_verify() { return Ok(false); }
        let is_circular = self.is_circular(&classes)?;
        // HotSpot counts the entries of the file, also if it has dropped them.
        ensure!(self, self.major < JAVA_1_5 || len == 2 + 8 * u32::from(count), "Wrong InnerClasses attribute length");
        Ok(is_circular)
    }

    /// check_inner_classes_circularity
    fn is_circular(&self, classes: &[InnerClass]) -> Result<bool> {
        for (i, class) in classes.iter().enumerate() {
            if self.is_in_itself(classes, class) { return Ok(true); }
            for other in &classes[i + 1..] {
                let is_duplicate = (class.inner, class.outer, class.name, class.flags) == (other.inner, other.outer, other.name, other.flags);
                ensure!(self, self.major < JAVA_1_5 || !is_duplicate, "Duplicate entry in InnerClasses attribute");
                if class.inner == other.inner { return Ok(true); }
            }
        }
        Ok(false)
    }

    /// inner_classes_check_loop_through_outer: with a slow and a fast one
    fn is_in_itself(&self, classes: &[InnerClass], class: &InnerClass) -> bool {
        let outer_of = |index: u16| {
            if index == 0 { return None; }
            classes.iter().find(|class| self.class_at(class.inner) == self.class_at(index)).map(|class| class.outer)
        };
        let (mut slow, mut fast) = (class.inner, class.outer);
        while fast != 0 {
            if slow != 0 && self.class_at(slow) == self.class_at(fast) { return true; }
            let Some(next) = outer_of(fast).and_then(outer_of) else { return false };
            fast = next;
            slow = outer_of(slow).unwrap_or(0);
        }
        false
    }

    /// parse_classfile_record_attribute
    fn check_record(&mut self, attribute_len: u32) -> Result<()> {
        let mut len = 2u32;
        for _ in 0..self.input.u2()? {
            self.input.require(6)?;
            let index = self.input.u2()?;
            let Some(name) = self.symbol(index) else { return Err(self.error(format_args!("Invalid constant pool index {index} for name in Record attribute"))) };
            self.field_name(name)?;
            let index = self.input.u2()?;
            let Some(descriptor) = self.symbol(index) else { return Err(self.error(format_args!("Invalid constant pool index {index} for descriptor in Record attribute"))) };
            self.field_signature(name, descriptor)?;
            len = len.wrapping_add(6);
            let mut seen = HashSet::new();
            for _ in 0..self.input.u2()? {
                let attribute = self.attribute(|index| format!("Invalid Record attribute name index {index}"))?;
                len = len.wrapping_add(6).wrapping_add(attribute.len);
                if attribute.name == b"Signature" {
                    ensure!(self, seen.insert(attribute.name), "Multiple Signature attributes for Record component");
                    ensure!(self, attribute.len == 2, "Invalid Signature attribute length {} in Record component", attribute.len);
                    self.check_signature_index()?;
                } else {
                    self.skip_once(&mut seen, &attribute, " for Record component")?;
                }
            }
        }
        ensure!(self, !self.needs_verify() || attribute_len == len, "Record attribute has wrong length");
        Ok(())
    }

    /// verify_legal_class_modifiers, and what old interfaces have besides
    fn class_modifiers(&self, mut flags: u16) -> Result<u16> {
        let has = |flag: u16| flags & flag != 0;
        if has(ACC_MODULE) {
            return Err(JavaError { class: "java/lang/NoClassDefFoundError", message: format!("{} is not a class because access_flag ACC_MODULE is set", self.class_name) }.into());
        }
        if has(ACC_INTERFACE) && self.major < JAVA_6 { flags |= ACC_ABSTRACT; }
        if !self.needs_verify() { return Ok(flags); }
        let has = |flag: u16| flags & flag != 0;
        let is_new = self.major >= JAVA_1_5;
        let is_illegal = has(ACC_ABSTRACT) && has(ACC_FINAL)
            || has(ACC_INTERFACE) && (!has(ACC_ABSTRACT) || is_new && has(ACC_SUPER | ACC_ENUM))
            || !has(ACC_INTERFACE) && is_new && has(ACC_ANNOTATION);
        if is_illegal { return Err(format_error(format!("Illegal class modifiers in class {}: 0x{flags:X}", self.class_name))); }
        Ok(flags)
    }

    /// verify_legal_field_modifiers
    fn field_modifiers(&self, flags: u16, is_interface: bool) -> Result<()> {
        if !self.needs_verify() { return Ok(()); }
        let has = |flag: u16| flags & flag != 0;
        let is_illegal = if is_interface {
            !has(ACC_PUBLIC) || !has(ACC_STATIC) || !has(ACC_FINAL) || has(ACC_PRIVATE | ACC_PROTECTED | ACC_VOLATILE | ACC_TRANSIENT)
                || self.major >= JAVA_1_5 && has(ACC_ENUM)
        } else {
            has_illegal_visibility(flags) || has(ACC_FINAL) && has(ACC_VOLATILE)
        };
        if is_illegal { return Err(format_error(format!("Illegal field modifiers in class {}: 0x{flags:X}", self.class_name))); }
        Ok(())
    }

    /// verify_legal_method_modifiers
    fn method_modifiers(&self, flags: u16, is_interface: bool, name: &[u8]) -> Result<()> {
        if !self.needs_verify() { return Ok(()); }
        let has = |flag: u16| flags & flag != 0;
        let is_strict = self.major < JAVA_17 && has(ACC_STRICT);
        let is_illegal = match (is_interface, self.major) {
            (true, JAVA_8..) => has(ACC_PUBLIC) == has(ACC_PRIVATE) || has(ACC_NATIVE | ACC_PROTECTED | ACC_FINAL | ACC_SYNCHRONIZED)
                || has(ACC_ABSTRACT) && (has(ACC_PRIVATE | ACC_STATIC) || is_strict),
            (true, JAVA_1_5..) => !has(ACC_PUBLIC) || !has(ACC_ABSTRACT)
                || has(ACC_PRIVATE | ACC_PROTECTED | ACC_STATIC | ACC_FINAL | ACC_SYNCHRONIZED | ACC_NATIVE | ACC_STRICT),
            (true, _) => !has(ACC_PUBLIC) || !has(ACC_ABSTRACT) || has(ACC_STATIC | ACC_FINAL | ACC_NATIVE),
            (false, _) if has_illegal_visibility(flags) => true,
            (false, major) if name == INIT => has(ACC_STATIC | ACC_FINAL | ACC_SYNCHRONIZED | ACC_NATIVE | ACC_ABSTRACT) || major >= JAVA_1_5 && has(ACC_BRIDGE),
            (false, major) => has(ACC_ABSTRACT) && (has(ACC_FINAL | ACC_NATIVE | ACC_PRIVATE | ACC_STATIC) || major >= JAVA_1_5 && (has(ACC_SYNCHRONIZED) || is_strict)),
        };
        if is_illegal { return Err(format_error(format!("Method {} in class {} has illegal modifiers: 0x{flags:X}", text(name), self.class_name))); }
        Ok(())
    }

    /// verify_legal_class_name
    fn class_name(&mut self, name: &[u8]) -> Result<()> {
        if !self.needs_verify() { return Ok(()); }
        let is_legal = if name.starts_with(b"[") {
            self.skip_field_type(name, false)?.is_some_and(<[u8]>::is_empty)
        } else if self.major < JAVA_1_5 {
            !name.starts_with(b"<") && self.skip_identifier(name, true).is_some_and(<[u8]>::is_empty)
        } else {
            is_unqualified_name(name, Legal::Class)
        };
        if is_legal { Ok(()) } else { Err(format_error(format!("Illegal class name \"{}\" in class file {}", text(name), self.class_name))) }
    }

    /// verify_legal_field_name
    fn field_name(&mut self, name: &[u8]) -> Result<()> {
        if !self.needs_verify() { return Ok(()); }
        let is_legal = if self.major < JAVA_1_5 {
            !name.starts_with(b"<") && self.skip_identifier(name, false).is_some_and(<[u8]>::is_empty)
        } else {
            is_unqualified_name(name, Legal::Field)
        };
        if is_legal { Ok(()) } else { Err(format_error(format!("Illegal field name \"{}\" in class {}", text(name), self.class_name))) }
    }

    /// verify_legal_method_name
    fn method_name(&mut self, name: &[u8]) -> Result<()> {
        if !self.needs_verify() { return Ok(()); }
        let is_legal = if name.starts_with(b"<") {
            name == INIT || name == CLINIT
        } else if self.major < JAVA_1_5 {
            self.skip_identifier(name, false).is_some_and(<[u8]>::is_empty)
        } else {
            is_unqualified_name(name, Legal::Method)
        };
        if is_legal { Ok(()) } else { Err(format_error(format!("Illegal method name \"{}\" in class {}", text(name), self.class_name))) }
    }

    /// verify_legal_field_signature
    fn field_signature(&mut self, name: &[u8], descriptor: &[u8]) -> Result<()> {
        if !self.needs_verify() || self.skip_field_type(descriptor, false)?.is_some_and(<[u8]>::is_empty) { return Ok(()); }
        Err(self.illegal_signature("Field", name, descriptor))
    }

    /// verify_legal_method_signature: the slots of the arguments
    fn method_signature(&mut self, name: &[u8], descriptor: &[u8]) -> Result<usize> {
        let mut size = 0;
        if let Some(mut rest) = descriptor.strip_prefix(b"(") {
            while let Some(next) = self.skip_field_type(rest, false)? {
                size += if matches!(rest[0], b'J' | b'D') { 2 } else { 1 };
                rest = next;
            }
            if let Some(result) = rest.strip_prefix(b")") {
                if self.skip_field_type(result, true)?.is_some_and(<[u8]>::is_empty) { return Ok(size); }
            }
        }
        Err(self.illegal_signature("Method", name, descriptor))
    }

    /// skip_over_field_signature: what follows the type that `descriptor` begins with, None if it isn't one.
    fn skip_field_type<'s>(&mut self, descriptor: &'s [u8], allows_void: bool) -> Result<Option<&'s [u8]>> {
        let dimensions = descriptor.iter().take_while(|&&c| c == b'[').count();
        ensure!(self, dimensions <= MAX_DIMENSIONS, "Array type descriptor has more than 255 dimensions");
        let Some((&kind, rest)) = descriptor[dimensions..].split_first() else { return Ok(None) };
        Ok(match kind {
            b'V' => (allows_void && dimensions == 0).then_some(rest),
            b'Z' | b'B' | b'C' | b'S' | b'I' | b'F' | b'J' | b'D' => Some(rest),
            b'L' if self.major < JAVA_1_5 => self.skip_identifier(rest, true).and_then(|rest| rest.strip_prefix(b";")),
            b'L' => {
                let Some(end) = rest.iter().position(|&c| c == b';') else { return Ok(None) };
                ensure!(self, is_unqualified_name(&rest[..end], Legal::Class), "Class name is empty or contains illegal character in descriptor");
                Some(&rest[end + 1..])
            }
            _ => None,
        })
    }

    /// skip_over_field_name: what follows the name that `text` begins with. For class files before Java 5.
    fn skip_identifier<'s>(&mut self, text: &'s [u8], allows_slash: bool) -> Option<&'s [u8]> {
        let mut rest = text;
        let mut is_after_slash = false;
        while let Some(&c) = rest.first() {
            let is_first = rest.len() == text.len();
            let (len, is_legal) = match c {
                b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => (1, true),
                b'0'..=b'9' if !is_first => (1, true),
                b'/' if allows_slash => {
                    if is_after_slash { return None; }
                    is_after_slash = true;
                    rest = &rest[1..];
                    continue;
                }
                0..128 => (1, false),
                _ => {
                    let (code, len) = next_character(rest);
                    (len, self.origin.definer.is_identifier(code, is_first))
                }
            };
            if !is_legal { return (!is_first).then_some(rest); }
            is_after_slash = false;
            rest = &rest[len..];
        }
        (!text.is_empty() && !is_after_slash).then_some(rest)
    }
}

#[derive(Default)]
struct Variables { table: Vec<Variable>, types: Vec<Variable> }

fn has_illegal_visibility(flags: u16) -> bool { (flags & (ACC_PUBLIC | ACC_PRIVATE | ACC_PROTECTED)).count_ones() > 1 }

/// verify_unqualified_name
fn is_unqualified_name(name: &[u8], legal: Legal) -> bool {
    !name.is_empty() && name.iter().enumerate().all(|(i, c)| match c {
        b'.' | b';' | b'[' => false,
        b'/' => legal == Legal::Class && i > 0 && name.get(i + 1).is_some_and(|&next| next != b'/'),
        b'<' | b'>' => legal != Legal::Method,
        _ => true,
    })
}

/// UTF8::is_legal_utf8. Old class files may have longer forms than needed.
fn is_legal_utf8(bytes: &[u8], allows_long_forms: bool) -> bool {
    let mut rest = bytes;
    loop {
        rest = match *rest {
            [] => return true,
            [0, ..] => return false,
            [1..128, ref rest @ ..] => rest,
            [a @ 0xC0..0xE0, b @ 0x80..0xC0, ref rest @ ..] => {
                let code = u32::from(a & 0x1F) << 6 | u32::from(b & 0x3F);
                if !allows_long_forms && code != 0 && code < 0x80 { return false; }
                rest
            }
            [a @ 0xE0..0xF0, b @ 0x80..0xC0, 0x80..0xC0, ref rest @ ..] => {
                if !allows_long_forms && a == 0xE0 && b < 0xA0 { return false; }
                rest
            }
            _ => return false,
        }
    }
}

/// UTF8::next_character: the first one, which isn't ASCII, and its length. `bytes` are legal.
fn next_character(bytes: &[u8]) -> (u32, usize) {
    let unit = |bytes: &[u8]| match *bytes {
        [a @ 0xC0..0xE0, b, ..] => (u32::from(a & 0x1F) << 6 | u32::from(b & 0x3F), 2),
        [a @ 0xE0..=0xFF, b, c, ..] => (u32::from(a & 0xF) << 12 | u32::from(b & 0x3F) << 6 | u32::from(c & 0x3F), 3),
        [a, ..] => (u32::from(a), 1),
        [] => (0, 0),
    };
    let (first, len) = unit(bytes);
    match (first, unit(&bytes[len..])) {
        (0xD800..0xDC00, (second @ 0xDC00..0xE000, second_len)) => (0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00), len + second_len),
        _ => (first, len),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_unqualified_name(b"a/b", Legal::Class) && is_unqualified_name(b"<x>", Legal::Field));
        for name in [&b""[..], b"/a", b"a/", b"a//b", b"a.b", b"a;", b"[I"] { assert!(!is_unqualified_name(name, Legal::Class), "{}", text(name)); }
        assert!(!is_unqualified_name(b"a/b", Legal::Method) && !is_unqualified_name(b"<x", Legal::Method));
    }

    #[test]
    fn utf8() {
        assert!(is_legal_utf8("aé€".as_bytes(), false) && is_legal_utf8(&[0xC0, 0x80], false));
        for bytes in [&[0][..], &[0xC1, 0x81], &[0xE0, 0x80, 0x80], &[0xC3], &[0xE2, 0x82], &[0x80], "😀".as_bytes()] { assert!(!is_legal_utf8(bytes, false)); }
        assert!(is_legal_utf8(&[0xC1, 0x81], true) && is_legal_utf8(&[0xE0, 0x81, 0x81], true));
        assert_eq!(next_character(&[0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80, b'a']), (0x1F600, 6));
        assert_eq!(next_character("é€".as_bytes()), (0xE9, 2));
    }
}
