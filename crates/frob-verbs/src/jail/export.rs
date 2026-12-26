//! Replay reads the project through the same handle as design imports.
//! Only publication may create directories, all private below exports/.

use std::io::{ErrorKind, Write};
use std::path::Path;

use cap_std::fs::{Dir, DirBuilder, DirBuilderExt, MetadataExt};
use frob_core::refusal::Repair;

use super::{
    HandlerFault, Project, argument_fields, open_checked, outside, parts, project, publish_new,
};

fn child(parent: &Dir, part: &str) -> Result<Dir, HandlerFault> {
    let checked = match parent.symlink_metadata(part) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut builder = DirBuilder::new();
            builder.mode(0o700);
            if let Err(e) = parent.create_dir_with(part, &builder)
                && e.kind() != ErrorKind::AlreadyExists
            {
                return Err(outside("out", "root-unset"));
            }
            parent
                .symlink_metadata(part)
                .map_err(|_| outside("out", "symlink-in-write-path"))?
        }
        Err(_) => return Err(outside("out", "root-unset")),
    };
    let dir = open_checked(parent, Path::new(part), &checked, "out")?;
    let opened = dir
        .dir_metadata()
        .map_err(|_| outside("out", "root-unset"))?;
    if opened.mode() & 0o777 != 0o700 {
        return Err(outside("out", "config-unprotected"));
    }
    Ok(dir)
}

pub(in crate::handlers) struct Export {
    project: Project,
    destination: Vec<String>,
}

impl Export {
    pub(in crate::handlers) fn new(root: &Path, out: &str) -> Result<Self, HandlerFault> {
        let destination = parts("out", out)?;
        if !out.ends_with(".html") {
            return Err(outside("out", "not-regular"));
        }
        Ok(Self {
            project: project(root, "out")?,
            destination: destination.into_iter().map(str::to_owned).collect(),
        })
    }

    pub(in crate::handlers) fn project(&self) -> &Project {
        &self.project
    }

    pub(in crate::handlers) fn relative(&self) -> String {
        format!("exports/{}", self.destination.join("/"))
    }

    pub(in crate::handlers) fn publish(&self, bytes: &[u8]) -> Result<(), HandlerFault> {
        let invalid = || outside("out", "not-regular");
        let (name, parents) = self.destination.split_last().ok_or_else(invalid)?;
        let mut dir = child(&self.project.dir, "exports")?;
        for parent in parents {
            dir = child(&dir, parent)?;
        }
        match dir.symlink_metadata(name) {
            Ok(m) if m.is_symlink() => return Err(outside("out", "symlink-in-write-path")),
            Ok(m) if m.nlink() > 1 => return Err(outside("out", "hard-linked-target")),
            Ok(_) => return Err(exists()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(invalid()),
        }
        publish_new(&dir, Path::new(name), |out| out.write_all(bytes)).map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                exists()
            } else {
                invalid()
            }
        })
    }
}

fn exists() -> HandlerFault {
    let mut fields = argument_fields("out", "a replay already exists at the destination");
    fields.observed = "existing destination".into();
    fields.required = "a new HTML filename".into();
    fields.repairs = vec![Repair::new("Choose another name with --out replay-2.html.")];
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}
