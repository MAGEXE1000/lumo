//! Non-destructive screenshot annotation document model (normalized `0.0..=1.0` coordinates).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnnotationTool {
    #[default]
    Pen,
    Highlighter,
    Arrow,
    Rect,
    Blur,
    Text,
    Crop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationKind {
    Pen(Vec<(f32, f32)>),
    Highlighter(Vec<(f32, f32)>),
    Arrow { from: (f32, f32), to: (f32, f32) },
    Rect { a: (f32, f32), b: (f32, f32) },
    Blur { a: (f32, f32), b: (f32, f32) },
    Text { at: (f32, f32), text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub kind: AnnotationKind,
    /// ARGB color (`0xAARRGGBB`).
    pub color: u32,
    /// Stroke / font base thickness in logical pixels (scaled to image dimensions).
    pub thickness: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnotationDoc {
    pub items: Vec<Annotation>,
    pub redo: Vec<Annotation>,
    /// Optional normalized crop rectangle `(x0, y0, x1, y1)` in `0.0..=1.0`.
    pub crop: Option<(f32, f32, f32, f32)>,
}

impl AnnotationDoc {
    pub fn push(&mut self, item: Annotation) {
        self.redo.clear();
        self.items.push(item);
    }

    pub fn undo(&mut self) -> bool {
        if let Some(last) = self.items.pop() {
            self.redo.push(last);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo.pop() {
            self.items.push(next);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.redo.clear();
        self.crop = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_doc_push_undo_redo_and_clear() {
        let mut doc = AnnotationDoc::default();
        assert!(!doc.can_undo());
        assert!(!doc.can_redo());

        let a1 = Annotation {
            kind: AnnotationKind::Pen(vec![(0.1, 0.1), (0.4, 0.5)]),
            color: 0xFFFF_453A,
            thickness: 3.5,
        };
        let a2 = Annotation {
            kind: AnnotationKind::Arrow { from: (0.2, 0.2), to: (0.8, 0.7) },
            color: 0xFFFF_FFFF,
            thickness: 4.0,
        };
        let a3 = Annotation {
            kind: AnnotationKind::Text { at: (0.5, 0.5), text: "Hello".into() },
            color: 0xFFFF_D60A,
            thickness: 3.0,
        };

        doc.push(a1.clone());
        doc.push(a2.clone());
        assert!(doc.can_undo());
        assert!(!doc.can_redo());
        assert_eq!(doc.items.len(), 2);

        assert!(doc.undo());
        assert_eq!(doc.items, vec![a1.clone()]);
        assert!(doc.can_redo());

        assert!(doc.redo());
        assert_eq!(doc.items, vec![a1.clone(), a2.clone()]);
        assert!(!doc.can_redo());

        // Pushing a new item clears the redo stack.
        assert!(doc.undo());
        doc.push(a3.clone());
        assert!(!doc.can_redo());
        assert_eq!(doc.items, vec![a1, a3]);

        doc.crop = Some((0.1, 0.1, 0.9, 0.9));
        doc.clear();
        assert!(!doc.can_undo());
        assert!(!doc.can_redo());
        assert_eq!(doc.crop, None);
    }
}
