use crate::{error::AppError, postgres::explain::PlanNode};
use std::collections::HashMap;

pub(crate) fn unreadable() -> AppError {
    AppError::new(
        "explain_plan",
        "The database returned no readable execution plan for this statement.",
        false,
    )
}

pub(super) fn root(mut children: Vec<PlanNode>) -> Result<PlanNode, AppError> {
    match children.len() {
        0 => Err(unreadable()),
        1 => Ok(children.pop().unwrap()),
        _ => Ok(PlanNode {
            node_type: "Query".into(),
            children,
            ..Default::default()
        }),
    }
}

pub(crate) fn sqlite_tree(rows: Vec<(i64, i64, String)>) -> Result<PlanNode, AppError> {
    type Children = HashMap<i64, Vec<(i64, String)>>;
    fn build(map: &mut Children, parent: i64, depth: usize) -> Result<Vec<PlanNode>, AppError> {
        let Some(rows) = map.remove(&parent) else {
            return Ok(vec![]);
        };
        if depth > 128 {
            return Err(unreadable());
        }
        rows.into_iter()
            .map(|(id, node_type)| {
                Ok(PlanNode {
                    scan_relation: node_type
                        .strip_prefix("SCAN ")
                        .filter(|source| {
                            !source.contains(" USING ") && !source.contains(" VIRTUAL TABLE ")
                        })
                        .map(str::to_owned),
                    node_type,
                    children: build(map, id, depth + 1)?,
                    ..Default::default()
                })
            })
            .collect()
    }
    let mut map = Children::new();
    for (id, parent, detail) in rows {
        map.entry(parent).or_default().push((id, detail));
    }
    let children = build(&mut map, 0, 1)?;
    if !map.is_empty() {
        return Err(unreadable());
    }
    root(children)
}

fn number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn actual(s: &str) -> Option<(f64, f64, f64)> {
    let (time, rows) = s.strip_prefix("actual time=")?.split_once(" rows=")?;
    let (a, b) = time.split_once("..")?;
    number(a)?;
    let (rows, loops) = rows.split_once(" loops=")?;
    Some((number(b)?, number(rows)?, number(loops)?))
}

fn cost(s: &str) -> Option<(Option<f64>, f64, f64)> {
    let (cost, rows) = s.strip_prefix("cost=")?.split_once(" rows=")?;
    let (start, end) = match cost.split_once("..") {
        Some((a, b)) => (Some(number(a)?), b),
        None => (None, cost),
    };
    Some((start, number(end)?, number(rows)?))
}

fn suffix(s: &str) -> Option<(&str, &str)> {
    s.strip_suffix(')')?.rsplit_once(" (")
}

fn mysql_node(mut label: &str) -> PlanNode {
    let mut node = PlanNode::default();
    if let Some(name) = label.strip_suffix(" (never executed)") {
        node.actual_loops = Some(0.);
        label = name.trim_end();
    } else if let Some((name, metrics)) = suffix(label)
        && let Some((time, rows, loops)) = actual(metrics)
    {
        node.actual_total_time = Some(time);
        node.actual_rows = Some(rows);
        node.actual_loops = Some(loops);
        label = name.trim_end();
    }
    if let Some((name, metrics)) = suffix(label)
        && let Some((start, end, rows)) = cost(metrics)
    {
        node.startup_cost = start;
        node.total_cost = Some(end);
        node.plan_rows = Some(rows);
        label = name.trim_end();
    }
    node.scan_relation = label.strip_prefix("Table scan on ").map(str::to_owned);
    node.node_type = label.into();
    node
}

pub(crate) fn mysql_tree(text: &str) -> Result<PlanNode, AppError> {
    let mut labels: Vec<(usize, String)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start_matches(' ');
        if let Some(label) = trimmed.strip_prefix("-> ") {
            labels.push(((line.len() - trimmed.len()) / 4, label.trim_end().into()));
        } else if let Some((_, label)) = labels.last_mut() {
            label.push('\n');
            label.push_str(line);
        }
    }
    // Consume children first, keeping siblings in database order.
    let mut pending: Vec<(usize, PlanNode)> = Vec::new();
    for (level, label) in labels.into_iter().rev() {
        if level >= 128 {
            return Err(unreadable());
        }
        let mut node = mysql_node(label.trim_end());
        while pending.last().is_some_and(|(depth, _)| *depth > level) {
            node.children.push(pending.pop().unwrap().1);
        }
        pending.push((level, node));
    }
    root(pending.into_iter().rev().map(|(_, node)| node).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_tree_reads_numbers_from_the_end_of_each_line() {
        let root = mysql_tree("-> Nested loop inner join  (cost=0.8 rows=0.333) (actual time=0.0449..800e-6 rows=2 loops=1)\n    -> Hash\n        -> Table scan on b1  (cost=1.46..2.05e+9 rows=143332)\n").unwrap();
        assert_eq!(root.node_type, "Nested loop inner join");
        assert_eq!(
            (root.startup_cost, root.total_cost, root.plan_rows),
            (None, Some(0.8), Some(0.333))
        );
        assert_eq!(
            (root.actual_total_time, root.actual_rows, root.actual_loops),
            (Some(800e-6), Some(2.0), Some(1.0))
        );
        let hash = &root.children[0];
        assert_eq!((hash.node_type.as_str(), hash.total_cost), ("Hash", None));
        assert_eq!(
            (hash.children[0].startup_cost, hash.children[0].total_cost),
            (Some(1.46), Some(2.05e9))
        );
    }

    #[test]
    fn mysql_tree_ignores_plan_text_inside_a_literal() {
        let root = mysql_tree("-> Filter: (a.note = 'x\\n    -> Table scan on fake  (cost=1 rows=1)')  (cost=0.55 rows=1)\n    -> Table scan on a  (cost=0.55 rows=3)\n").unwrap();
        assert_eq!((root.total_cost, root.children.len()), (Some(0.55), 1));
        let bare = mysql_tree("-> Filter: (a.note = '  (cost=1 rows=2)')\n").unwrap();
        assert_eq!(bare.total_cost, None);
    }

    #[test]
    fn several_roots_get_one_parent() {
        let root = mysql_tree("-> first\n-> second (never executed)").unwrap();
        assert_eq!(root.node_type, "Query");
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[1].actual_loops, Some(0.0));
    }

    #[test]
    fn sqlite_tree_follows_parent_ids() {
        let root = sqlite_tree(vec![
            (3, 0, "CO-ROUTINE x".into()),
            (7, 3, "SCAN t".into()),
            (9, 0, "SCAN x".into()),
        ])
        .unwrap();
        assert_eq!(root.node_type, "Query");
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].children[0].node_type, "SCAN t");
        assert_eq!(root.children[1].total_cost, None);
    }

    #[test]
    fn unusable_plans_are_errors() {
        let deep = (0..129)
            .map(|i| format!("{}-> select\n", "    ".repeat(i)))
            .collect::<String>();
        for plan in [
            mysql_tree(""),
            sqlite_tree(vec![]),
            mysql_tree(&deep),
            sqlite_tree((1..=129).map(|i| (i, i - 1, "scan".into())).collect()),
            sqlite_tree(vec![(1, 1, "loop".into())]),
        ] {
            assert_eq!(plan.unwrap_err().code, "explain_plan");
        }
    }
}
