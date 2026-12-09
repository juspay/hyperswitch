use common_enums::observability::cursor::{CursorDirection, SortOrder};
use serde::{Deserialize, Serialize};

/// How a list request asks for one page.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CursorPagination<S> {
    /// Most items to return.
    pub limit: Option<u16>,
    /// Whether to read the page after or before the cursor.
    #[serde(default)]
    pub direction: CursorDirection,
    /// Field the list is sorted by, carrying the cursor when there is one.
    pub sort_by: S,
    /// Order of the sorted field.
    #[serde(default)]
    pub order: SortOrder,
}

/// One page of a list, with the cursors that lead to its neighbours.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CursorPage<T, C = String> {
    /// Items on the page.
    pub items: Vec<T>,
    /// Cursor of the page after this one, when there is one.
    pub next_cursor: Option<C>,
    /// Cursor of the page before this one, when there is one.
    pub prev_cursor: Option<C>,
}

/// A page request resolved into what a query needs.
#[derive(Clone, Debug)]
pub struct PaginationQuery<S> {
    /// Whether to read the page after or before the cursor.
    pub direction: CursorDirection,
    /// Field the list is sorted by, carrying the cursor when there is one.
    pub sort_by: S,
    /// Order of the sorted field.
    pub order: SortOrder,
    /// Number of items in one page.
    pub fetch_limit: u16,
}

impl<S> CursorPagination<S> {
    /// Returns the page size, defaulted and kept within the maximum.
    pub fn request_limit(&self, default_limit: u16, max_limit: u16) -> u16 {
        self.limit.unwrap_or(default_limit).clamp(1, max_limit)
    }

    /// Resolves the request into what a query needs.
    pub fn into_query(self, default_limit: u16, max_limit: u16) -> PaginationQuery<S> {
        let fetch_limit = self.request_limit(default_limit, max_limit);
        PaginationQuery {
            direction: self.direction,
            sort_by: self.sort_by,
            order: self.order,
            fetch_limit,
        }
    }

    /// Returns the next and previous cursors for a page of items.
    pub fn build_cursors<T>(&self, items: &[T], has_more: bool) -> (Option<S>, Option<S>)
    where
        S: CursorSort<T>,
    {
        let first_cursor = items.first().map(|item| self.sort_by.cursor_at(item));
        let last_cursor = items.last().map(|item| self.sort_by.cursor_at(item));
        let cursor_supplied = self.sort_by.cursor_supplied();
        match self.direction {
            CursorDirection::Next => (
                last_cursor.filter(|_| has_more),
                first_cursor.filter(|_| cursor_supplied),
            ),
            CursorDirection::Previous => (
                last_cursor.filter(|_| cursor_supplied),
                first_cursor.filter(|_| has_more),
            ),
        }
    }
}

impl<S> PaginationQuery<S> {
    /// Returns whether the query reads rows in ascending order.
    pub fn ascending(&self) -> bool {
        match (self.order, self.direction) {
            (SortOrder::Asc, CursorDirection::Next)
            | (SortOrder::Desc, CursorDirection::Previous) => true,
            (SortOrder::Asc, CursorDirection::Previous)
            | (SortOrder::Desc, CursorDirection::Next) => false,
        }
    }
}

/// A sort field that can point at an item of a list.
pub trait CursorSort<T>: Sized {
    /// Returns this sort field with its cursor at the item.
    fn cursor_at(&self, item: &T) -> Self;
    /// Returns whether the request carried a cursor.
    fn cursor_supplied(&self) -> bool;
}
