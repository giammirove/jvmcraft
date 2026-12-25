use core::fmt;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;

use color_eyre::eyre::{eyre, Result};
use log::debug;

use crate::class_loader::dictionary::Dictionary;
use crate::runtime::jvm::link_resolver::{MethodTag, GETSTATIC};
use crate::{notimpl, utils::*};

/// A loadable ConstantValue (JVMS §4.7.2) resolved from the constant pool.
/// String is returned as its decoded text so the caller can intern/heap-alloc.
#[derive(Debug, Clone)]
pub enum ConstantValueSlot {
  Int(i32),
  Long(i64),
  Float(f32),
  Double(f64),
  Str(String),
}

#[derive(Default, Debug, Clone)]

enum CpInfoTagEnum {
  #[default]
  None = 0,
  Class = 7,
  Fieldref = 9,
  Methodref = 10,
  Interfaceref = 11,
  String = 8,
  Integer = 3,
  Float = 4,
  Long = 5,
  Double = 6,
  NameAndType = 12,
  Utf8 = 1,
  MethodHandle = 15,
  MethodType = 16,
  Dynamic = 17,
  InvokeDynamic = 18,
  Module = 19,
  Package = 20,
}

impl CpInfoTagEnum {
  fn from_num(tag: ju1) -> Result<CpInfoTagEnum> {
    match tag {
      1 => Ok(CpInfoTagEnum::Utf8),
      3 => Ok(CpInfoTagEnum::Integer),
      4 => Ok(CpInfoTagEnum::Float),
      5 => Ok(CpInfoTagEnum::Long),
      6 => Ok(CpInfoTagEnum::Double),
      7 => Ok(CpInfoTagEnum::Class),
      8 => Ok(CpInfoTagEnum::String),
      9 => Ok(CpInfoTagEnum::Fieldref),
      10 => Ok(CpInfoTagEnum::Methodref),
      11 => Ok(CpInfoTagEnum::Interfaceref),
      12 => Ok(CpInfoTagEnum::NameAndType),
      // 13,14
      15 => Ok(CpInfoTagEnum::MethodHandle),
      16 => Ok(CpInfoTagEnum::MethodType),
      17 => Ok(CpInfoTagEnum::Dynamic),
      18 => Ok(CpInfoTagEnum::InvokeDynamic),
      19 => Ok(CpInfoTagEnum::Module),
      20 => Ok(CpInfoTagEnum::Package),
      _ => Err(eyre!("cp info tag not handled: {:?}", tag)),
    }
  }
}

#[derive(Debug, Clone)]
pub(crate) struct RefInfo {
  class_index: ju2,
  name_and_type_index: ju2,
}

impl RefInfo {
  pub(crate) fn get_class_index(&self) -> ju2 {
    self.class_index
  }

  pub(crate) fn _get_name_and_type_index(&self) -> ju2 {
    self.name_and_type_index
  }
}

#[derive(Debug, Clone)]
pub(crate) struct StringInfo {
  string_index: ju2,
}

impl StringInfo {
  pub(crate) fn get_string_index(&self) -> ju2 {
    self.string_index
  }
}

#[derive(Debug, Clone)]
pub(crate) struct NumericInfo {
  bytes: ju4,
}

impl NumericInfo {
  pub(crate) fn int(&self) -> i32 {
    self.bytes as i32
  }

  pub(crate) fn float(&self) -> f32 {
    f32::from_bits(self.bytes as u32)
  }
}

#[derive(Debug, Clone)]
pub(crate) struct BigNumericInfo {
  high_bytes: ju4,
  low_bytes: ju4,
}

impl BigNumericInfo {
  pub(crate) fn value(&self) -> ju8 {
    (self.high_bytes << 32) + self.low_bytes
  }
}

#[derive(Debug, Clone)]
pub(crate) struct NameAndTypeInfo {
  name_index: ju2,
  descriptor_index: ju2,
}

#[derive(Debug, Clone)]
pub(crate) struct Utf8Info {
  /// Where the pool's text has it, decoded.
  start: u32,
  end: u32,
}

/// Where a CONSTANT_Dynamic's word has whether it is of a reference type.
const REFERENCE_SHIFT: u32 = 32;

/// The instructions for fields and methods come one after another.
const FIRST_MEMBER_OPCODE: u8 = GETSTATIC;

/// Of all Utf8 entries.
#[derive(Default, Debug, Clone)]
struct Text {
  decoded: String,
  /// The entries that aren't ASCII as the class file has them, by `Utf8Info::start`.
  modified: Vec<(u32, Box<[ju1]>)>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct MethodHandleInfo {
  reference_kind: ju1,  // Ref kind (like Ref_invokeStatic)
  reference_index: ju2, // reference in ConstantPool to MethodRef
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct MethodTypeInfo {
  descriptor_index: ju2,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct DynamicInfo {
  bootstrap_method_attr_index: ju2,
  name_and_type_index: ju2,
}

impl DynamicInfo {
}

impl ConstantPool {
  /// Without the text: in HotSpot that is in the symbol table, which isn't a part of the metaspace.
  pub(crate) fn metadata_size(&self) -> usize { size_of_val(&self.tags[..]) + size_of_val(&self.values[..]) }

  /// CONSTANT_Dynamic_info at `index` → (bootstrap_method_attr_index, name,
  /// field descriptor). JVMS §4.4.10.
  pub(crate) fn resolve_dynamic(&self, index: ju2) -> Result<(ju2, String, String)> {
    match &self.resolve_index(index)?.info {
      CpInfoInfoEnum::Dynamic(info) => {
        let (name, descriptor) = self.resolve_name_and_type(index)?;
        Ok((info.bootstrap_method_attr_index, name, descriptor))
      }
      other => Err(eyre!("[!] Index {:?} is not Dynamic but {:?}", index, other)),
    }
  }
}

#[derive(Debug, Clone)]
pub(crate) struct InvokeDynamicInfo {
  bootstrap_method_attr_index: ju2,
  name_and_type_index: ju2,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct ModuleInfo {
  name_index: ju2,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct PackageInfo {
  name_index: ju2,
}

#[derive(Debug, Clone)]
pub(crate) struct ClassInfo {
  name_index: ju2,
}

#[derive(Default, Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum CpInfoInfoEnum {
  #[default]
  None,
  Fieldref(RefInfo),
  Methodref(RefInfo),
  Interfaceref(RefInfo),
  // ============================================== //
  String(StringInfo),
  // ============================================== //
  Integer(NumericInfo),
  Float(NumericInfo),
  // ============================================== //
  Long(BigNumericInfo),
  Double(BigNumericInfo),
  // ============================================== //
  NameAndType(NameAndTypeInfo),
  // ============================================== //
  Utf8(Utf8Info),
  // ============================================== //
  MethodHandle(MethodHandleInfo),
  // ============================================== //
  MethodType(MethodTypeInfo),
  // ============================================== //
  Dynamic(DynamicInfo),
  InvokeDynamic(InvokeDynamicInfo),
  // ============================================== //
  Module(ModuleInfo),
  // ============================================== //
  Package(PackageInfo),
  // ============================================== //
  Class(ClassInfo),
}

impl fmt::Display for CpInfoInfoEnum {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "{:?}", self)
  }
}

impl Utf8Info {
  /// `bytes` in Modified UTF-8, decoded to the end of the pool's `text`.
  fn new(bytes: &[u8], text: &mut Text) -> Self {
    let start = text.decoded.len() as u32;
    match std::str::from_utf8(bytes) {
      Ok(ascii) if ascii.is_ascii() => {
        text.decoded.push_str(ascii);
      }
      _ => {
        text.decoded.push_str(&decode_modified_utf8(bytes));
        text.modified.push((start, bytes.into()));
      }
    }
    Utf8Info { start, end: text.decoded.len() as u32 }
  }

  fn name_str<'a>(&self, pool: &'a ConstantPool) -> &'a str {
    &pool.text.decoded[self.start as usize..self.end as usize]
  }

  /// Raw UTF-16 code units, preserving lone surrogates (unlike `name_str`,
  /// whose String form is lossy on them). Used by String `ldc`.
  fn utf16(&self, pool: &ConstantPool) -> Vec<u16> {
    // An empty entry starts where the next one does.
    let modified = if self.start == self.end { None } else { pool.text.modified.binary_search_by_key(&self.start, |e| e.0).ok() };
    match modified {
      Some(i) => decode_modified_utf8_u16(&pool.text.modified[i].1),
      None => self.name_str(pool).bytes().map(u16::from).collect(),
    }
  }
}

/// Decode JVM Modified UTF-8 (JVMS §4.4.7) to a Rust String.
/// Differences from standard UTF-8:
/// - Null (U+0000) is encoded as C0 80 (not 00)
/// - Supplementary chars (U+10000+) use surrogate pairs in CESU-8 style
///
/// Decode Modified UTF-8 to raw UTF-16 code units. Unlike a String, this
/// preserves LONE SURROGATES (e.g. U+D800 encoded as ED A0 80): Java strings
/// are UTF-16 and may legitimately contain them (Mauve Pattern.UnicodeSimpleCategory
/// tests `\p{Cs}` against a lone surrogate literal). The final String conversion
/// in `decode_modified_utf8` is lossy on surrogates; callers that must retain
/// them (String `ldc`) use these units via `alloc_string_utf16`.
pub(crate) fn decode_modified_utf8_u16(bytes: &[u8]) -> Vec<u16> {
  let mut chars: Vec<u16> = Vec::with_capacity(bytes.len());
  let mut i = 0;
  while i < bytes.len() {
    let b = bytes[i];
    if b == 0 {
      // Standard UTF-8 null byte — shouldn't appear in Modified UTF-8, treat as U+0000
      chars.push(0);
      i += 1;
    } else if b & 0x80 == 0 {
      // 1-byte: 0xxxxxxx
      chars.push(b as u16);
      i += 1;
    } else if b & 0xE0 == 0xC0 {
      // 2-byte: 110xxxxx 10xxxxxx
      if i + 1 >= bytes.len() { break; }
      let c = (((b & 0x1F) as u16) << 6) | ((bytes[i + 1] & 0x3F) as u16);
      chars.push(c);
      i += 2;
    } else if b & 0xF0 == 0xE0 {
      // 3-byte: 1110xxxx 10xxxxxx 10xxxxxx
      if i + 2 >= bytes.len() { break; }
      let c = (((b & 0x0F) as u16) << 12)
        | (((bytes[i + 1] & 0x3F) as u16) << 6)
        | ((bytes[i + 2] & 0x3F) as u16);
      chars.push(c);
      i += 3;
    } else {
      // 4-byte or invalid — skip
      chars.push(0xFFFD);
      i += 1;
    }
  }
  chars
}

pub(crate) fn decode_modified_utf8(bytes: &[u8]) -> String {
  String::from_utf16_lossy(&decode_modified_utf8_u16(bytes))
}

impl Utf8Info {
  fn parse(bytes: &[u8], text: &mut Text) -> Result<Utf8Info> {
    let length: usize = u16::from_be_bytes(bytes[0..2].try_into()?) as usize;

    Ok(Utf8Info::new(&bytes[2..2 + length], text))
  }
}

impl ParseInfo<NumericInfo> for NumericInfo {
  fn parse(bytes: &[u8]) -> Result<NumericInfo> {
    let bytes = u32::from_be_bytes(bytes[0..4].try_into()?) as ju4;

    Ok(NumericInfo { bytes })
  }
}

impl ParseInfo<BigNumericInfo> for BigNumericInfo {
  fn parse(bytes: &[u8]) -> Result<BigNumericInfo> {
    let high_bytes = u32::from_be_bytes(bytes[0..4].try_into()?) as ju4;

    let low_bytes = u32::from_be_bytes(bytes[4..8].try_into()?) as ju4;

    Ok(BigNumericInfo {
      high_bytes,
      low_bytes,
    })
  }
}

impl ParseInfo<StringInfo> for StringInfo {
  fn parse(bytes: &[u8]) -> Result<StringInfo> {
    let string_index = u16::from_be_bytes(bytes[0..2].try_into()?);

    Ok(StringInfo { string_index })
  }
}

impl ParseInfo<RefInfo> for RefInfo {
  fn parse(bytes: &[u8]) -> Result<RefInfo> {
    let class_index = u16::from_be_bytes(bytes[0..2].try_into()?);

    let name_and_type_index = u16::from_be_bytes(bytes[2..4].try_into()?);

    Ok(RefInfo {
      class_index,
      name_and_type_index,
    })
  }
}

impl ParseInfo<NameAndTypeInfo> for NameAndTypeInfo {
  fn parse(bytes: &[u8]) -> Result<NameAndTypeInfo> {
    let name_index = u16::from_be_bytes(bytes[0..2].try_into()?);

    let descriptor_index = u16::from_be_bytes(bytes[2..4].try_into()?);

    Ok(NameAndTypeInfo {
      name_index,
      descriptor_index,
    })
  }
}

impl ParseInfo<PackageInfo> for PackageInfo {
  fn parse(bytes: &[u8]) -> Result<PackageInfo> {
    let name_index = ju2_from_bytes(&bytes[0..2])?;

    Ok(PackageInfo { name_index })
  }
}

impl ParseInfo<ClassInfo> for ClassInfo {
  fn parse(bytes: &[u8]) -> Result<ClassInfo> {
    let name_index = ju2_from_bytes(&bytes[0..2])?;

    Ok(ClassInfo { name_index })
  }
}

impl ParseInfo<DynamicInfo> for DynamicInfo {
  fn parse(bytes: &[u8]) -> Result<DynamicInfo> {
    let bootstrap_method_attr_index = ju2_from_bytes(&bytes[0..2])?;

    let name_and_type_index = ju2_from_bytes(&bytes[2..4])?;

    Ok(DynamicInfo {
      bootstrap_method_attr_index,
      name_and_type_index,
    })
  }
}

impl ParseInfo<InvokeDynamicInfo> for InvokeDynamicInfo {
  fn parse(bytes: &[u8]) -> Result<InvokeDynamicInfo> {
    let bootstrap_method_attr_index = ju2_from_bytes(&bytes[0..2])?;

    let name_and_type_index = ju2_from_bytes(&bytes[2..4])?;

    Ok(InvokeDynamicInfo {
      bootstrap_method_attr_index,
      name_and_type_index,
    })
  }
}

impl ParseInfo<MethodTypeInfo> for MethodTypeInfo {
  fn parse(bytes: &[u8]) -> Result<MethodTypeInfo> {
    let descriptor_index = ju2_from_bytes(&bytes[0..2])?;

    Ok(MethodTypeInfo { descriptor_index })
  }
}

impl ParseInfo<MethodHandleInfo> for MethodHandleInfo {
  fn parse(bytes: &[u8]) -> Result<MethodHandleInfo> {
    let reference_kind = bytes[0];

    let reference_index = ju2_from_bytes(&bytes[1..3])?;

    Ok(MethodHandleInfo {
      reference_kind,
      reference_index,
    })
  }
}

impl MethodHandleInfo {
  pub(crate) fn get_reference_kind(&self) -> ju1 {
    self.reference_kind
  }

  pub(crate) fn get_reference_index(&self) -> ju2 {
    self.reference_index
  }
}

impl MethodTypeInfo {
  pub(crate) fn get_descriptor_index(&self) -> ju2 {
    self.descriptor_index
  }
}

impl CpInfoInfoEnum {
  fn from_tag(tag: &CpInfoTagEnum, bytes: &[u8], text: &mut Text) -> Result<CpInfoInfoEnum> {
    let res = match tag {
      CpInfoTagEnum::Utf8 => CpInfoInfoEnum::Utf8(Utf8Info::parse(bytes, text)?),
      CpInfoTagEnum::Integer => CpInfoInfoEnum::Integer(NumericInfo::parse(bytes)?),
      CpInfoTagEnum::Float => CpInfoInfoEnum::Float(NumericInfo::parse(bytes)?),
      CpInfoTagEnum::Long => CpInfoInfoEnum::Long(BigNumericInfo::parse(bytes)?),
      CpInfoTagEnum::Double => CpInfoInfoEnum::Double(BigNumericInfo::parse(bytes)?),
      CpInfoTagEnum::String => CpInfoInfoEnum::String(StringInfo::parse(bytes)?),
      CpInfoTagEnum::Fieldref => CpInfoInfoEnum::Fieldref(RefInfo::parse(bytes)?),
      CpInfoTagEnum::Methodref => CpInfoInfoEnum::Methodref(RefInfo::parse(bytes)?),
      CpInfoTagEnum::Interfaceref => CpInfoInfoEnum::Interfaceref(RefInfo::parse(bytes)?),
      CpInfoTagEnum::NameAndType => CpInfoInfoEnum::NameAndType(NameAndTypeInfo::parse(bytes)?),
      CpInfoTagEnum::Module => CpInfoInfoEnum::Module(ModuleInfo { name_index: PackageInfo::parse(bytes)?.name_index }),
      CpInfoTagEnum::Package => CpInfoInfoEnum::Package(PackageInfo::parse(bytes)?),
      CpInfoTagEnum::Class => CpInfoInfoEnum::Class(ClassInfo::parse(bytes)?),
      CpInfoTagEnum::Dynamic => CpInfoInfoEnum::Dynamic(DynamicInfo::parse(bytes)?),
      CpInfoTagEnum::InvokeDynamic => {
        CpInfoInfoEnum::InvokeDynamic(InvokeDynamicInfo::parse(bytes)?)
      }
      CpInfoTagEnum::MethodType => CpInfoInfoEnum::MethodType(MethodTypeInfo::parse(bytes)?),
      CpInfoTagEnum::MethodHandle => CpInfoInfoEnum::MethodHandle(MethodHandleInfo::parse(bytes)?),
      _ => {
        notimpl!("CpInfo not recognized for tag: {:?}", tag)
      }
    };

    Ok(res)
  }

  /// Its tag, and the word that the pool keeps (HotSpot's _tags and base()).
  fn pack(&self) -> (ju1, ju8) {
    let pair = |high: ju2, low: ju2| (high as ju8) << 16 | low as ju8;
    match self {
      CpInfoInfoEnum::None => (0, 0),
      CpInfoInfoEnum::Utf8(n) => (1, (n.start as ju8) << 32 | n.end as ju8),
      CpInfoInfoEnum::Integer(n) => (3, n.int() as ju8),
      CpInfoInfoEnum::Float(n) => (4, n.float().to_bits() as ju8),
      CpInfoInfoEnum::Long(n) => (5, n.value()),
      CpInfoInfoEnum::Double(n) => (6, n.value()),
      CpInfoInfoEnum::Class(n) => (7, n.name_index as ju8),
      CpInfoInfoEnum::String(n) => (8, n.string_index as ju8),
      CpInfoInfoEnum::Fieldref(n) => (9, pair(n.class_index, n.name_and_type_index)),
      CpInfoInfoEnum::Methodref(n) => (10, pair(n.class_index, n.name_and_type_index)),
      CpInfoInfoEnum::Interfaceref(n) => (11, pair(n.class_index, n.name_and_type_index)),
      CpInfoInfoEnum::NameAndType(n) => (12, pair(n.name_index, n.descriptor_index)),
      CpInfoInfoEnum::MethodHandle(n) => (15, pair(n.reference_kind as ju2, n.reference_index)),
      CpInfoInfoEnum::MethodType(n) => (16, n.descriptor_index as ju8),
      CpInfoInfoEnum::Dynamic(n) => (17, pair(n.bootstrap_method_attr_index, n.name_and_type_index)),
      CpInfoInfoEnum::InvokeDynamic(n) => (18, pair(n.bootstrap_method_attr_index, n.name_and_type_index)),
      CpInfoInfoEnum::Module(n) => (19, n.name_index as ju8),
      CpInfoInfoEnum::Package(n) => (20, n.name_index as ju8),
    }
  }

  fn unpack(tag: ju1, value: ju8) -> Self {
    let (high, low) = ((value >> 16) as ju2, value as ju2);
    let reference = RefInfo { class_index: high, name_and_type_index: low };
    let number = NumericInfo { bytes: value as u32 as ju4 };
    let big = BigNumericInfo { high_bytes: value >> 32, low_bytes: value as u32 as ju4 };
    match tag {
      0 => CpInfoInfoEnum::None,
      1 => CpInfoInfoEnum::Utf8(Utf8Info { start: (value >> 32) as u32, end: value as u32 }),
      3 => CpInfoInfoEnum::Integer(number),
      4 => CpInfoInfoEnum::Float(number),
      5 => CpInfoInfoEnum::Long(big),
      6 => CpInfoInfoEnum::Double(big),
      7 => CpInfoInfoEnum::Class(ClassInfo { name_index: low }),
      8 => CpInfoInfoEnum::String(StringInfo { string_index: low }),
      9 => CpInfoInfoEnum::Fieldref(reference),
      10 => CpInfoInfoEnum::Methodref(reference),
      11 => CpInfoInfoEnum::Interfaceref(reference),
      12 => CpInfoInfoEnum::NameAndType(NameAndTypeInfo { name_index: high, descriptor_index: low }),
      15 => CpInfoInfoEnum::MethodHandle(MethodHandleInfo { reference_kind: high as ju1, reference_index: low }),
      16 => CpInfoInfoEnum::MethodType(MethodTypeInfo { descriptor_index: low }),
      17 => CpInfoInfoEnum::Dynamic(DynamicInfo { bootstrap_method_attr_index: high, name_and_type_index: low }),
      18 => CpInfoInfoEnum::InvokeDynamic(InvokeDynamicInfo { bootstrap_method_attr_index: high, name_and_type_index: low }),
      19 => CpInfoInfoEnum::Module(ModuleInfo { name_index: low }),
      20 => CpInfoInfoEnum::Package(PackageInfo { name_index: low }),
      _ => unreachable!("packed by `pack`"),
    }
  }

  /// In the class file, which has it at `bytes`.
  fn get_size(&self, bytes: &[u8]) -> usize {
    // 1 to consider the tag
    1 + match self {
      CpInfoInfoEnum::Utf8(_) => 2 + u16::from_be_bytes([bytes[1], bytes[2]]) as usize,
      CpInfoInfoEnum::Integer(_) => 4,
      CpInfoInfoEnum::Float(_) => 4,
      CpInfoInfoEnum::Long(_) => 8,
      CpInfoInfoEnum::Double(_) => 8,
      CpInfoInfoEnum::String(_) => 2,
      CpInfoInfoEnum::Fieldref(_) => 4,
      CpInfoInfoEnum::Methodref(_) => 4,
      CpInfoInfoEnum::Interfaceref(_) => 4,
      CpInfoInfoEnum::NameAndType(_) => 4,
      CpInfoInfoEnum::Package(_) | CpInfoInfoEnum::Module(_) => 2,
      CpInfoInfoEnum::Class(_) => 2,
      CpInfoInfoEnum::Dynamic(_) => 4,
      CpInfoInfoEnum::InvokeDynamic(_) => 4,
      CpInfoInfoEnum::MethodType(_) => 2,
      CpInfoInfoEnum::MethodHandle(_) => 3,
      _ => notimpl!("get size not impl for {:?}", self),
    }
  }
}

#[derive(Debug, Clone)]
pub struct CpInfo {
  info: CpInfoInfoEnum,
}

impl CpInfo {
  fn parse(bytes: &[u8], text: &mut Text) -> Result<(CpInfo, usize)> {
    let tag = CpInfoTagEnum::from_num(bytes[0])?;

    let info = CpInfoInfoEnum::from_tag(&tag, &bytes[1..], text)?;

    let size = info.get_size(bytes);

    let cpinfo = CpInfo { info };

    Ok((cpinfo, size))
  }

  pub(crate) fn get_info(&self) -> &CpInfoInfoEnum {
    &self.info
  }
}

#[derive(Debug)]
pub struct ConstantPool {
  /// JVM_CONSTANT_*, by index. 0: no entry (JVMS 4.4), as the second half of a long.
  pub(crate) tags: Vec<ju1>,
  /// By index: the bits of a number, or what the class file has.
  pub(crate) values: Vec<ju8>,
  text: Text,
  /// Of the class file
  pub(crate) major_version: ju2,
  /// Of the loader that has defined the class. None: it isn't defined yet.
  pub(crate) dictionary: Option<&'static Dictionary>,
  /// A bit for each entry whose class is loaded, see `klass_at`.
  resolved_classes: OnceLock<Box<[AtomicU64]>>,
  /// For which instructions a field or method was linked: bit 0 is getstatic, bit 7 invokeinterface.
  linked_members: OnceLock<Box<[AtomicU8]>>,
}

impl fmt::Display for ConstantPool {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    writeln!(f, "Constant Pool {}", self.size())?;

    for (i, entry) in self.entries() { writeln!(f, "\t{} {:?}", i, entry.get_info())?; }

    Ok(())
  }
}

impl ConstantPool {
  pub(crate) fn parse(bytes: &[u8]) -> Result<(ConstantPool, usize)> {
    debug!("[-] Parsing Constant Pools");

    let mut index: usize = 0;

    let count: usize = u16::from_be_bytes(bytes[0..2].try_into()?) as usize;
    let mut pool = ConstantPool::empty();
    pool.tags.reserve_exact(count - 1);
    pool.values.reserve_exact(count - 1);

    debug!("    Found {:?} constant pools", count - 1);

    index += 2;

    // The constant_pool table is indexed from 1 to constant_pool_count - 1.
    let mut i = 1;

    while i < count {
      let slice = &bytes[index..];

      let (cpinfo, bytes_read) = CpInfo::parse(slice, &mut pool.text)?;

      index += bytes_read;

      // https://docs.oracle.com/javase/specs/jvms/se17/html/jvms-4.html#jvms-4.4.5
      // ony valid for long and double
      let mut add_fake_entry = false;

      match cpinfo.info {
        CpInfoInfoEnum::Double(_) | CpInfoInfoEnum::Long(_) => {
          add_fake_entry = true;
        }
        _ => {}
      };

      i += 1;

      pool.push_entry(cpinfo.info);

      if add_fake_entry {
        i += 1;

        pool.push_entry(CpInfoInfoEnum::None);
      }
    }

    pool.text.decoded.shrink_to_fit();
    // A descriptor may come behind the constant.
    for i in 1..pool.size() as ju2 {
      if let CpInfoInfoEnum::Dynamic(_) = pool.resolve_index(i)?.info {
        let is_reference = pool.resolve_name_and_type(i).is_ok_and(|(_, d)| d.starts_with(['L', '[']));
        pool.values[i as usize] |= (is_reference as u64) << REFERENCE_SHIFT;
      }
    }
    Ok((pool, index))
  }

  pub(crate) fn size(&self) -> usize {
    self.tags.len()
  }

  pub(crate) fn empty() -> ConstantPool {
    // There is no entry 0.
    ConstantPool { tags: vec![0], values: vec![0], text: Text::default(), major_version: 0, dictionary: None, resolved_classes: OnceLock::new(), linked_members: OnceLock::new() }
  }

  fn push_entry(&mut self, info: CpInfoInfoEnum) -> ju2 {
    let index = ju2::try_from(self.size()).expect("CP overflow");
    let (tag, value) = info.pack();
    self.tags.push(tag);
    self.values.push(value);
    index
  }

  /// Append a Utf8 entry. Returns its 1-based CP index.
  pub(crate) fn append_utf8(&mut self, s: &str) -> ju2 {
    // Encode as JVM Modified UTF-8 (JVMS §4.4.7). For ASCII this is identical to UTF-8.
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
    for c in s.encode_utf16() {
      if c == 0x0000 {
        bytes.push(0xC0);
        bytes.push(0x80);
      } else if c < 0x80 {
        bytes.push(c as u8);
      } else if c < 0x800 {
        bytes.push(0xC0 | ((c >> 6) as u8));
        bytes.push(0x80 | ((c & 0x3F) as u8));
      } else {
        bytes.push(0xE0 | ((c >> 12) as u8));
        bytes.push(0x80 | (((c >> 6) & 0x3F) as u8));
        bytes.push(0x80 | ((c & 0x3F) as u8));
      }
    }
    let utf8 = Utf8Info::new(&bytes, &mut self.text);
    self.push_entry(CpInfoInfoEnum::Utf8(utf8))
  }

  /// Re-point the Class entry at `class_index` to the Utf8 at `name_utf8_index`
  /// (HotSpot ConstantPool::klass_name_at_put). Used to give a hidden class's
  /// `this_class` entry its mangled name.
  pub(crate) fn set_class_name_index(&mut self, class_index: ju2, name_utf8_index: ju2) -> Result<()> {
    if self.tags.get(class_index as usize) != Some(&7) { return Err(eyre!("CP index {} is not a Class entry", class_index)); }
    self.values[class_index as usize] = name_utf8_index as ju8;
    Ok(())
  }

  /// Append a Class entry referring to an existing Utf8 (name) index.
  pub(crate) fn append_class(&mut self, name_utf8_index: ju2) -> ju2 {
    self.push_entry(CpInfoInfoEnum::Class(ClassInfo { name_index: name_utf8_index }))
  }

  /// Append a NameAndType entry.
  pub(crate) fn append_name_and_type(&mut self, name_utf8_index: ju2, descriptor_utf8_index: ju2) -> ju2 {
    self.push_entry(CpInfoInfoEnum::NameAndType(NameAndTypeInfo {
      name_index: name_utf8_index,
      descriptor_index: descriptor_utf8_index,
    }))
  }

  /// Append a Methodref entry.
  pub(crate) fn append_methodref(&mut self, class_index: ju2, name_and_type_index: ju2) -> ju2 {
    self.push_entry(CpInfoInfoEnum::Methodref(RefInfo {
      class_index,
      name_and_type_index,
    }))
  }

  /// The entries with their indices.
  fn entries(&self) -> impl Iterator<Item = (ju2, CpInfo)> + '_ {
    (1..self.size()).map(|i| (i as ju2, CpInfo { info: CpInfoInfoEnum::unpack(self.tags[i], self.values[i]) }))
  }

  /// One more than the index of the last entry with one of these tags.
  pub(crate) fn end_of(&self, tags: &[ju1]) -> usize { self.tags.iter().rposition(|tag| tags.contains(tag)).map_or(0, |i| i + 1) }

  /// Whether the CONSTANT_Dynamic at `index` is of a reference type: then its entry in the
  /// resolved references is its value (HotSpot's rewriter makes such an ldc fast_aldc),
  /// otherwise the box of it.
  pub(crate) fn is_reference_dynamic(&self, index: usize) -> bool { self.values[index] >> REFERENCE_SHIFT != 0 }

  pub(crate) fn resolve_index(&self, index: ju2) -> Result<CpInfo> {
    match self.tags.get(index as usize) {
      Some(&tag) if index != 0 => Ok(CpInfo { info: CpInfoInfoEnum::unpack(tag, self.values[index as usize]) }),
      _ => Err(eyre!("{:?} not found in constant pool {:?}", index, self.size())),
    }
  }

  pub(crate) fn resolve_name(&self, index: ju2) -> Result<String> { Ok(self.name_at(index)?.to_owned()) }

  /// `resolve_name` without a copy.
  pub(crate) fn name_at(&self, index: ju2) -> Result<&str> {
    let utf8 = self.resolve_index(index)?;

    match &utf8.info {
      CpInfoInfoEnum::Utf8(info) => Ok(info.name_str(self)),
      _ => Err(eyre!("{:?} is not a utf8 but is {:?}", index, utf8.info)),
    }
  }

  /// Like `resolve_name` but returns raw UTF-16 units, preserving lone
  /// surrogates for String `ldc` (a Rust String would lose them).
  pub(crate) fn resolve_name_utf16(&self, index: ju2) -> Result<Vec<u16>> {
    let utf8 = self.resolve_index(index)?;
    match &utf8.info {
      CpInfoInfoEnum::Utf8(info) => Ok(info.utf16(self)),
      _ => Err(eyre!("{:?} is not a utf8 but is {:?}", index, utf8.info)),
    }
  }

  /// Resolve a ConstantValue-attribute entry (JVMS §4.7.2) to a runtime Slot.
  /// Handles the primitive/long/float/double/int families directly. For a
  /// String constant the slot can't be built here (it needs heap allocation),
  /// so the Utf8 text is returned via the `String` arm of the result so the
  /// caller can intern it. `descriptor` is the field's type descriptor, used to
  /// width-narrow integral constants (byte/short/char/boolean all stored as
  /// Integer in the constant pool).
  pub(crate) fn resolve_constant_value(&self, index: ju2) -> Result<ConstantValueSlot> {
    let entry = self.resolve_index(index)?;
    match &entry.info {
      CpInfoInfoEnum::Integer(n) => Ok(ConstantValueSlot::Int(n.int())),
      CpInfoInfoEnum::Float(n) => Ok(ConstantValueSlot::Float(n.float())),
      CpInfoInfoEnum::Long(n) => Ok(ConstantValueSlot::Long(n.value() as i64)),
      CpInfoInfoEnum::Double(n) => Ok(ConstantValueSlot::Double(f64::from_bits(n.value()))),
      CpInfoInfoEnum::String(s) => {
        let text = self.resolve_name(s.get_string_index())?;
        Ok(ConstantValueSlot::Str(text))
      }
      _ => Err(eyre!("ConstantValue index {} is not a loadable constant: {:?}", index, entry.info)),
    }
  }

  /// What the VM calls the class of an entry; the name in the class file if it isn't loaded.
  pub(crate) fn resolve_class_name(&self, index: ju2) -> Result<String> {
    if index == 0 {
      return Ok("".to_string());
    }

    let class = self.resolve_index(index)?;

    match &class.info {
      CpInfoInfoEnum::Class(info) => {
        if info.name_index == 0 {
          return Ok("".to_string());
        }

        let name = self.resolve_name(info.name_index)?;
        Ok(match self.dictionary { Some(dictionary) => dictionary.vm_name(name), None => name })
      }
      _ => Err(eyre!("[!] Index {:?} is not Class but {:?}", index, class)),
    }
  }

  pub(crate) fn resolve_name_and_type(&self, index: ju2) -> Result<(String, String)> {
    let name_and_type_index = self.resolve_name_and_type_index(index)?;

    let name_and_type = self.resolve_index(name_and_type_index)?;

    match &name_and_type.info {
      CpInfoInfoEnum::NameAndType(info) => {
        // TODO: is it true tho the +1  ?
        Ok((
          self.resolve_name(info.name_index)?,
          self.resolve_name(info.descriptor_index)?,
        ))
      }
      _ => Err(eyre!(
        "[!] Index {:?} is not Class but {:?}",
        index,
        name_and_type
      )),
    }
  }

  /// ConstantPool::klass_ref_index_at: the entry of the class that an entry is, or that has its field or method.
  pub(crate) fn class_index_of(&self, index: ju2) -> Option<ju2> {
    match &self.resolve_index(index).ok()?.info {
      CpInfoInfoEnum::Class(_) => Some(index),
      CpInfoInfoEnum::Fieldref(info) => Some(info.get_class_index()),
      CpInfoInfoEnum::Methodref(info) | CpInfoInfoEnum::Interfaceref(info) => Some(info.get_class_index()),
      CpInfoInfoEnum::MethodHandle(info) => self.class_index_of(info.get_reference_index()),
      _ => None,
    }
  }

  #[inline]
  pub(crate) fn is_class_resolved(&self, index: ju2) -> bool {
    self.resolved_classes.get().and_then(|bits| bits.get(index as usize / 64))
      .is_some_and(|word| word.load(Ordering::Acquire) >> (index % 64) & 1 != 0)
  }
  pub(crate) fn set_class_resolved(&self, index: ju2) {
    let bits = self.resolved_classes.get_or_init(|| (0..self.size().div_ceil(64)).map(|_| AtomicU64::new(0)).collect());
    if let Some(word) = bits.get(index as usize / 64) { word.fetch_or(1 << (index % 64), Ordering::Release); }
  }

  #[inline]
  pub(crate) fn is_member_linked(&self, index: ju2, opcode: u8) -> bool {
    self.linked_members.get().and_then(|members| members.get(index as usize))
      .is_some_and(|member| member.load(Ordering::Acquire) >> (opcode - FIRST_MEMBER_OPCODE) & 1 != 0)
  }
  pub(crate) fn set_member_linked(&self, index: ju2, opcode: u8) {
    let members = self.linked_members.get_or_init(|| (0..self.size()).map(|_| AtomicU8::new(0)).collect());
    if let Some(member) = members.get(index as usize) { member.fetch_or(1 << (opcode - FIRST_MEMBER_OPCODE), Ordering::Release); }
  }

  /// Whether a Methodref or an InterfaceMethodref is at `index`.
  pub(crate) fn method_tag_at(&self, index: ju2) -> Option<MethodTag> {
    match &self.resolve_index(index).ok()?.info {
      CpInfoInfoEnum::Methodref(_) => Some(MethodTag::Class),
      CpInfoInfoEnum::Interfaceref(_) => Some(MethodTag::Interface),
      _ => None,
    }
  }

  pub(crate) fn resolve_class(&self, index: ju2) -> Result<ju2> {
    let value = self.resolve_index(index)?;

    match &value.info {
      CpInfoInfoEnum::Class(classinfo) => Ok(classinfo.name_index),
      _ => Err(eyre!("[!] Index {:?} is not Class but {:?}", index, value)),
    }
  }

  pub(crate) fn resolve_field_ref(&self, index: ju2) -> Result<(String, String, String)> {
    let value = self.resolve_index(index)?;

    let refinfo = match &value.info {
      CpInfoInfoEnum::Fieldref(refinfo) => refinfo,
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not FieldRef but {:?}",
          index,
          value
        ))
      }
    };

    let class = self.resolve_class_name(refinfo.get_class_index())?;

    let (name, _type) = self.resolve_name_and_type(index)?;

    Ok((class, name, _type))
  }

  pub(crate) fn resolve_method_ref(&self, index: ju2) -> Result<(String, String, String)> {
    let value = self.resolve_index(index)?;

    let refinfo = match &value.info {
      CpInfoInfoEnum::Methodref(refinfo) => refinfo,
      CpInfoInfoEnum::Interfaceref(refinfo) => refinfo,
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not MethodRef but {:?}",
          index,
          value
        ));
      }
    };

    let class = self.resolve_class_name(refinfo.get_class_index())?;

    let (name, _type) = self.resolve_name_and_type(index)?;

    Ok((class, name, _type))
  }

  pub(crate) fn resolve_method_handle(&self, index: ju2) -> Result<(ju1, String, String, String)> {
    let value = self.resolve_index(index)?;
    let metinfo = match &value.info {
      CpInfoInfoEnum::MethodHandle(metinfo) => metinfo,
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not MethodHandle but {:?}",
          index,
          value
        ));
      }
    };

    let reference_kind = metinfo.get_reference_kind();
    let reference_index = metinfo.get_reference_index();

    let (ref_class, ref_name, ref_type) = if reference_kind <= 4 {
      // Field access (getField, getStatic, putField, putStatic)
      self.resolve_field_ref(reference_index)?
    } else {
      // Method invocation
      self.resolve_method_ref(reference_index)?
    };

    Ok((reference_kind, ref_class, ref_name, ref_type))
  }

  pub(crate) fn resolve_method_type(&self, index: ju2) -> Result<String> {
    let value = self.resolve_index(index)?;
    let metinfo = match &value.info {
      CpInfoInfoEnum::MethodType(metinfo) => metinfo,
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not MethodType but {:?}",
          index,
          value
        ));
      }
    };

    let descriptor_index = metinfo.get_descriptor_index();

    let descriptor_str = self.resolve_name(descriptor_index)?;

    Ok(descriptor_str)
  }

  pub(crate) fn resolve_invokedynamic(&self, index: ju2) -> Result<(ju2, String, String)> {
    let value = self.resolve_index(index)?;

    let refinfo = match &value.info {
      CpInfoInfoEnum::InvokeDynamic(refinfo) => refinfo,
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not MethodRef but {:?}",
          index,
          value
        ));
      }
    };

    let (name, _type) = self.resolve_name_and_type(index)?;

    Ok((refinfo.bootstrap_method_attr_index, name, _type))
  }

  fn resolve_name_and_type_index(&self, index: ju2) -> Result<ju2> {
    let value = self.resolve_index(index)?;

    match &value.info {
      CpInfoInfoEnum::NameAndType(_) => Ok(index),
      CpInfoInfoEnum::Fieldref(refinfo) => Ok(refinfo.name_and_type_index),
      CpInfoInfoEnum::Methodref(refinfo) => Ok(refinfo.name_and_type_index),
      CpInfoInfoEnum::Interfaceref(refinfo) => Ok(refinfo.name_and_type_index),
      CpInfoInfoEnum::InvokeDynamic(refinfo) => Ok(refinfo.name_and_type_index),
      CpInfoInfoEnum::Dynamic(refinfo) => Ok(refinfo.name_and_type_index),
      _ => Err(eyre!("[!] Index {:?} is not Ref but {:?}", index, value)),
    }
  }

  pub(crate) fn _resolve_static(&self, index: ju2) -> Result<()> {
    let value = self.resolve_index(index)?;

    match &value.info {
      CpInfoInfoEnum::Fieldref(refinfo) => {
        let class = self.resolve_class_name(refinfo.class_index)?;

        // TODO: this works only for static fields in the same class
        // TODO: based on class find the correct Class struct and use it instead
        let name_and_type = self.resolve_name_and_type(refinfo.name_and_type_index)?;

        debug!("Index: {:?} -> {:?}", index, refinfo);

        debug!("Class: {:?}", class);

        debug!("Name: {:?}", name_and_type);
      }
      _ => {
        return Err(eyre!(
          "[!] Index {:?} is not FieldRed but {:?}",
          index,
          value
        ))
      }
    }

    Ok(())
  }

  pub(crate) fn _resolve_float(&self, index: ju2) -> Result<ju4> {
    let value = self.resolve_index(index)?;

    match &value.info {
      CpInfoInfoEnum::Float(num) => Ok(num.bytes),
      _ => Err(eyre!("[!] Index {:?} is not Float but {:?}", index, value)),
    }
  }

  /// Find an existing Utf8 entry by value, or return None.
  pub(crate) fn find_utf8(&self, value: &str) -> Option<ju2> {
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Utf8(info) = &entry.info {
        if info.name_str(self) == value {
          return Some(i);
        }
      }
    }
    None
  }

  /// Add a Utf8 entry, returning its 1-based index.
  pub(crate) fn add_utf8(&mut self, value: &str) -> ju2 {
    if let Some(idx) = self.find_utf8(value) {
      return idx;
    }
    self.append_utf8(value)
  }

  /// Find an existing Class entry by name, or return None.
  pub(crate) fn find_class(&self, name: &str) -> Option<ju2> {
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Class(info) = &entry.info {
        if let Ok(n) = self.name_at(info.name_index) {
          if n == name {
            return Some(i);
          }
        }
      }
    }
    None
  }

  /// Add a Class entry, returning its 1-based index.
  pub(crate) fn add_class(&mut self, name: &str) -> ju2 {
    if let Some(idx) = self.find_class(name) {
      return idx;
    }
    let name_idx = self.add_utf8(name);
    self.push_entry(CpInfoInfoEnum::Class(ClassInfo { name_index: name_idx }))
  }

  /// Add a NameAndType entry, returning its 1-based index.
  pub(crate) fn add_name_and_type(&mut self, name: &str, descriptor: &str) -> ju2 {
    let name_idx = self.add_utf8(name);
    let desc_idx = self.add_utf8(descriptor);
    // Check if this N&T already exists
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::NameAndType(info) = &entry.info {
        if info.name_index == name_idx && info.descriptor_index == desc_idx {
          return i;
        }
      }
    }
    self.push_entry(CpInfoInfoEnum::NameAndType(NameAndTypeInfo {
        name_index: name_idx,
        descriptor_index: desc_idx,
      }))
  }

  /// Add a Methodref entry, returning its 1-based index.
  pub(crate) fn add_methodref(&mut self, class: &str, name: &str, descriptor: &str) -> ju2 {
    let class_idx = self.add_class(class);
    let nat_idx = self.add_name_and_type(name, descriptor);
    // Check if already exists
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Methodref(info) = &entry.info {
        if info.class_index == class_idx && info.name_and_type_index == nat_idx {
          return i;
        }
      }
    }
    self.push_entry(CpInfoInfoEnum::Methodref(RefInfo {
        class_index: class_idx,
        name_and_type_index: nat_idx,
      }))
  }

  /// Add a Fieldref entry from class name, field name, and descriptor.
  pub(crate) fn add_fieldref(&mut self, class: &str, name: &str, descriptor: &str) -> ju2 {
    let class_idx = self.add_class(class);
    let nat_idx = self.add_name_and_type(name, descriptor);
    self.add_fieldref_raw(class_idx, nat_idx)
  }

  /// Add a Fieldref entry from pre-resolved class and name_and_type indices.
  pub(crate) fn add_fieldref_raw(&mut self, class_idx: ju2, nat_idx: ju2) -> ju2 {
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Fieldref(info) = &entry.info {
        if info.class_index == class_idx && info.name_and_type_index == nat_idx {
          return i;
        }
      }
    }
    self.push_entry(CpInfoInfoEnum::Fieldref(RefInfo {
        class_index: class_idx,
        name_and_type_index: nat_idx,
      }))
  }

  /// Add an Integer constant pool entry, returning its 1-based index.
  pub(crate) fn add_integer(&mut self, value: i32) -> ju2 {
    // Check if already exists
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Integer(info) = &entry.info {
        if info.int() == value {
          return i;
        }
      }
    }
    self.push_entry(CpInfoInfoEnum::Integer(NumericInfo { bytes: value as ju4 }))
  }

  /// Add an InterfaceMethodref entry, returning its 1-based index.
  pub(crate) fn add_interfaceref(&mut self, class: &str, name: &str, descriptor: &str) -> ju2 {
    let class_idx = self.add_class(class);
    let nat_idx = self.add_name_and_type(name, descriptor);
    for (i, entry) in self.entries() {
      if let CpInfoInfoEnum::Interfaceref(info) = &entry.info {
        if info.class_index == class_idx && info.name_and_type_index == nat_idx {
          return i;
        }
      }
    }
    self.push_entry(CpInfoInfoEnum::Interfaceref(RefInfo {
        class_index: class_idx,
        name_and_type_index: nat_idx,
      }))
  }
}
