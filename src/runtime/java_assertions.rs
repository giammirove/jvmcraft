//! Which classes have their assertions enabled (javaAssertions.cpp).

/// What -ea, -da, -esa and -dsa say.
#[derive(Debug, Clone, Default)]
pub(crate) struct JavaAssertions {
  /// Internal names, as on the command line.
  pub(crate) classes: Vec<(String, bool)>,
  /// Those with `...`: of a package and those below it. "": the unnamed one.
  pub(crate) packages: Vec<(String, bool)>,
  pub(crate) user_default: bool,
  pub(crate) system_default: bool,
}

impl JavaAssertions {
  /// JavaAssertions::addOption, for what follows the colon.
  pub(crate) fn add_option(&mut self, name: &str, enable: bool) {
    match name.strip_suffix("...") {
      Some(package) => self.packages.push((package.replace('.', "/"), enable)),
      None => self.classes.push((name.replace('.', "/"), enable)),
    }
  }

  /// JavaAssertions::enabled. The last option for a class or package counts.
  pub(crate) fn enabled(&self, class: &str, is_system_class: bool) -> bool {
    let find = |list: &[(String, bool)], name: &str| list.iter().rev().find(|(n, _)| n == name).map(|(_, enable)| *enable);
    find(&self.classes, class).or_else(|| match class.rfind('/') {
      None => find(&self.packages, ""),
      Some(end) => {
        let package = &class[..end];
        let above = package.rmatch_indices('/').map(|(at, _)| &package[..at]);
        std::iter::once(package).chain(above).find_map(|p| find(&self.packages, p))
      }
    }).unwrap_or(if is_system_class { self.system_default } else { self.user_default })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_most_specific_option_counts() {
    let mut assertions = JavaAssertions { user_default: true, ..Default::default() };
    for (name, enable) in [("a.b...", false), ("a.b.c...", true), ("a.b.X", true), ("a.b.X", false), ("a.b.c.Y", false), ("...", false)] {
      assertions.add_option(name, enable);
    }
    let enabled = |class| assertions.enabled(class, false);
    assert!(!enabled("a/b/X") && !enabled("a/b/Z") && !enabled("a/b/d/Z") && !enabled("a/b/c/Y") && !enabled("Z"));
    assert!(enabled("a/b/c/Z") && enabled("a/b/c/d/Z") && enabled("a/Z") && enabled("a/bc/Z"));
    assert!(!assertions.enabled("java/lang/String", true));
  }
}
