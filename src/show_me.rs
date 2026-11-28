//! Tableau "Show Me" logic: which mark types make sense for the current pills.

use crate::models::{FieldRole, MarkType, MarksShelf, Shelves};

/// Resolve `Auto` to a concrete mark type from the shelves.
pub fn resolve_mark_type(shelves: &Shelves, marks: &MarksShelf) -> MarkType {
    if marks.mark_type != MarkType::Auto {
        return marks.mark_type;
    }

    let dims = shelves
        .columns
        .iter()
        .filter(|f| f.role == FieldRole::Dimension)
        .count();
    let measures = shelves
        .rows
        .iter()
        .filter(|f| f.role == FieldRole::Measure)
        .count();
    let continuous_x = shelves
        .columns
        .first()
        .map(|f| !f.discrete)
        .unwrap_or(false);

    if marks.size.is_some() {
        return MarkType::Circle;
    }
    match (dims, measures, continuous_x) {
        (1, 1, true) => MarkType::Line,
        (1, 1, false) => MarkType::Bar,
        (1, 0, _) => MarkType::Bar,
        (0, 1, _) => MarkType::Text,
        (0, 2.., _) => MarkType::Circle,
        (2.., 1.., _) => MarkType::Bar,
        _ => MarkType::Table,
    }
}

/// Mark types shown as valid (highlighted) in the Show Me grid.
pub fn valid_mark_types(shelves: &Shelves) -> Vec<MarkType> {
    let dims = shelves
        .columns
        .iter()
        .chain(shelves.rows.iter())
        .filter(|f| f.role == FieldRole::Dimension)
        .count();
    let measures = shelves
        .rows
        .iter()
        .filter(|f| f.role == FieldRole::Measure)
        .count();
    let continuous_x = shelves
        .columns
        .first()
        .map(|f| !f.discrete)
        .unwrap_or(false);

    if measures == 0 {
        return vec![MarkType::Table, MarkType::Text];
    }
    let mut valid = vec![MarkType::Bar, MarkType::Table, MarkType::Text];
    if dims >= 1 {
        valid.push(MarkType::Pie);
        if continuous_x {
            valid.push(MarkType::Line);
            valid.push(MarkType::Area);
        } else {
            valid.push(MarkType::Bar);
        }
    }
    if measures >= 2 {
        valid.push(MarkType::Circle);
        valid.push(MarkType::Square);
    }
    valid.sort_by_key(|m| *m as u8);
    valid.dedup();
    valid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ShelfField;

    fn shelf(name: &str, role: FieldRole, discrete: bool) -> ShelfField {
        ShelfField::new(name, role, discrete)
    }

    #[test]
    fn resolves_dimension_measure_to_bar() {
        let shelves = Shelves {
            columns: vec![shelf("region", FieldRole::Dimension, true)],
            rows: vec![shelf("sales", FieldRole::Measure, false)],
            ..Default::default()
        };
        assert_eq!(resolve_mark_type(&shelves, &MarksShelf::default()), MarkType::Bar);
        assert!(valid_mark_types(&shelves).contains(&MarkType::Bar));
        assert!(valid_mark_types(&shelves).contains(&MarkType::Pie));
    }

    #[test]
    fn resolves_continuous_dimension_to_line() {
        let shelves = Shelves {
            columns: vec![shelf("date", FieldRole::Dimension, false)],
            rows: vec![shelf("sales", FieldRole::Measure, false)],
            ..Default::default()
        };
        assert_eq!(resolve_mark_type(&shelves, &MarksShelf::default()), MarkType::Line);
    }

    #[test]
    fn size_mark_forces_scatter() {
        let shelves = Shelves {
            columns: vec![shelf("region", FieldRole::Dimension, true)],
            rows: vec![shelf("sales", FieldRole::Measure, false)],
            ..Default::default()
        };
        let marks = MarksShelf {
            size: Some(shelf("profit", FieldRole::Measure, false)),
            ..Default::default()
        };
        assert_eq!(resolve_mark_type(&shelves, &marks), MarkType::Circle);
    }
}
