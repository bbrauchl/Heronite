//! Resolve the winning files before linking them into one FUSE lower directory.
//! A later file masks the entire earlier subtree. Only directories merge.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Tree(HashMap<OsString, Node>);

enum Node {
    Directory(Tree),
    File(PathBuf),
    Link(PathBuf),
}

pub(super) fn consolidate(layers: &[PathBuf], into: &Path) -> io::Result<()> {
    let mut tree = Tree::default();
    for layer in layers {
        tree.merge(layer)?;
    }
    tree.write(into)
}

impl Tree {
    fn merge(&mut self, root: &Path) -> io::Result<()> {
        for item in fs::read_dir(root)? {
            let item = item?;
            let kind = item.file_type()?;
            let name = item.file_name();
            if kind.is_dir() {
                let mut child = match self.0.remove(&name) {
                    Some(Node::Directory(tree)) => tree,
                    _ => Tree::default(),
                };
                child.merge(&item.path())?;
                self.0.insert(name, Node::Directory(child));
            } else if kind.is_file() {
                self.0.insert(name, Node::File(item.path()));
            } else if kind.is_symlink() {
                self.0.insert(name, Node::Link(fs::read_link(item.path())?));
            }
        }
        Ok(())
    }

    fn write(self, into: &Path) -> io::Result<()> {
        fs::create_dir(into)?;
        for (name, node) in self.0 {
            let dest = into.join(name);
            match node {
                Node::Directory(tree) => tree.write(&dest)?,
                Node::Link(target) => symlink(target, dest)?,
                Node::File(source) => link_or_copy(&source, &dest)?,
            }
        }
        Ok(())
    }
}

fn link_or_copy(source: &Path, dest: &Path) -> io::Result<()> {
    if let Err(e) = fs::hard_link(source, dest) {
        if e.kind() == io::ErrorKind::AlreadyExists {
            return Err(e);
        }
        // A different filesystem or a drive without hard links. Never truncate
        // an existing link, which would also change the installed mod.
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create_new(dest)?;
        io::copy(&mut input, &mut output)?;
        output.set_permissions(input.metadata()?.permissions())?;
    }
    Ok(())
}
