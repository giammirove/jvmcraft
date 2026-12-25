use core::fmt;
use std::sync::Arc;

use color_eyre::eyre::Result;
use log::debug;

use crate::{
  class_loader::{attributes::*, constant_pool::*, symbols::intern},
  utils::*,
};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct FieldInfo {
  access_flags: ju2,
  /// Both are interned (HotSpot Symbol*).
  name: Arc<str>,
  descriptor: Arc<str>,
  attributes: Attributes,
}

impl fmt::Display for FieldInfo {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "FieldInfo {} {}", self.name, self.descriptor)
  }
}

impl FieldInfo {
  fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(FieldInfo, usize)> {
    let mut index: usize = 0;

    let access_flags: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let name_index: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    index += 2;

    let name = intern(cp.name_at(name_index)?);

    let descriptor_index: ju2 = ju2_from_bytes(get_slice_arr(bytes, index, 2))?;

    let descriptor = intern(cp.name_at(descriptor_index)?);

    index += 2;

    let (attributes, attributes_size) = Attributes::parse(&bytes[index..], cp, super::attributes::Place::Field)?;

    index += attributes_size;


    Ok((
      FieldInfo {
        access_flags,
        name,
        descriptor,
        attributes,
      },
      index,
    ))
  }

  pub(crate) fn new(access_flags: ju2, name: &str, descriptor: &str) -> FieldInfo {
    FieldInfo {
      access_flags,
      name: intern(name),
      descriptor: intern(descriptor),
      attributes: Attributes::new(vec![]),
    }
  }

  /// Create a synthetic field for JVM-injected fields not present in class files.
  pub(crate) fn synthetic(name: &str, descriptor: &str, is_static: bool) -> FieldInfo {
    let flags: ju2 = if is_static { 0x0018 } else { 0x0010 }; // STATIC|FINAL or just FINAL
    FieldInfo::new(flags, name, descriptor)
  }

  pub fn get_name(&self) -> &str {
    &self.name
  }

  pub(crate) fn name_symbol(&self) -> &Arc<str> { &self.name }

  pub fn get_descriptor(&self) -> &str {
    &self.descriptor
  }

  /// Signature attribute (JVMS §4.7.9) — the generic type, e.g.
  /// "Ljava/util/Map<Ljava/lang/String;LFoo;>;". Field.signature. `holder` is its class.
  pub fn get_generic_signature<'a>(&self, holder: &'a super::class_file::ClassFile) -> Option<&'a str> {
    holder.name_at(self.attributes.signature_index()?).ok()
  }

  pub fn get_access_flags(&self) -> ju2 {
    self.access_flags
  }

  pub fn _get_attributes(&self) -> &Attributes {
    &self.attributes
  }

  pub(crate) fn raw_type_annotations(&self) -> Option<&[u8]> { self.attributes.raw_type_annotations() }

  pub fn get_raw_annotations(&self) -> Option<&[u8]> {
    self.attributes.raw_annotations()
  }

  /// ciField::is_stable, for a class that may have such annotations: once it isn't 0 or null, it never
  /// changes, and neither do the elements of an array there.
  #[cfg(jit)]
  pub(crate) fn has_stable_annotation(&self) -> bool {
    (0..self.attributes.len()).any(|i| matches!(self.attributes.get(i).get_info(),
      AttributeInfoInfoEnum::RuntimeVisibleAnnotations(annotations) if annotations.has_annotation("Ljdk/internal/vm/annotation/Stable;")))
  }
  pub(crate) fn is_final(&self) -> bool { self.get_access_flags() & 0x0010 != 0 }
  pub(crate) fn is_volatile(&self) -> bool { self.get_access_flags() & 0x0040 != 0 }

  pub fn is_static(&self) -> bool {
    (self.access_flags & 0x0008) == 0x0008
  }

  /// Constant-pool index of this field's ConstantValue attribute, if present.
  /// JVMS §4.7.2: a static field may carry a ConstantValue that the JVM must
  /// assign at class init time (before <clinit>), which is the only place
  /// `static final X = literal` values come from when there's no <clinit>.
  pub fn get_constant_value_index(&self) -> Option<ju2> {
    self.attributes.attributes.iter().find_map(|a| {
      if let AttributeInfoInfoEnum::ConstantValue(cv) = a.get_info() {
        Some(cv.index())
      } else {
        None
      }
    })
  }

  pub fn is_public(&self) -> bool {
    (self.access_flags & 0x0001) == 0x0001
  }
}

#[derive(Debug)]
pub struct Fields {
  fields_count: ju2,
  fields: Vec<FieldInfo>,
}

impl Fields {
  pub(crate) fn metadata_size(&self) -> usize {
    size_of_val(&self.fields[..]) + self.fields.iter().map(|field| field.attributes.metadata_size()).sum::<usize>()
  }

  pub fn parse(bytes: &[u8], cp: &ConstantPool) -> Result<(Fields, usize)> {
    debug!("[-] Parsing Fields");

    let mut fields: Vec<FieldInfo> = vec![];

    let mut index: usize = 0;

    let fields_count: ju2 = u16::from_be_bytes(bytes[0..2].try_into().unwrap());

    debug!("    Found {:?} fields", fields_count);
    index += 2;

    for _ in 0..fields_count {
      let slice = &bytes[index..];

      let (field, size) = FieldInfo::parse(slice, cp)?;

      //debug!("    Field: {:?}", field);
      index += size;

      fields.push(field);
    }

    Ok((
      {
        Fields {
          fields_count,
          fields,
        }
      },
      index,
    ))
  }

  pub fn empty() -> Fields {
    Fields {
      fields_count: 0,
      fields: vec![],
    }
  }

  pub fn put_field(&mut self, field: FieldInfo) {
    self.fields_count += 1;

    self.fields.push(field);
  }

  pub fn get_fields(&self) -> &Vec<FieldInfo> {
    &self.fields
  }

  pub fn _get_field(&self, index: usize) -> &FieldInfo {
    &self.fields[index]
  }
}
