//! 分页参数：列表查询的默认值、上限与偏移量归一化。
//!
//! 所有分页查询都必须经 [`PageParams`] 归一化，禁止各层各自 clamp。

/// 默认页码。
pub const DEFAULT_PAGE: i64 = 1;
/// 默认每页数量。
pub const DEFAULT_PAGE_SIZE: i64 = 10;
/// 每页数量上限。
pub const MAX_PAGE_SIZE: i64 = 100;

/// 归一化后的分页参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageParams {
    /// 页码，从 1 开始。
    page: i64,
    /// 每页数量，`1..=MAX_PAGE_SIZE`。
    page_size: i64,
}

impl PageParams {
    /// 归一化页码与每页数量：缺省取默认值，页码最小 1，每页数量落在 `1..=100`。
    pub fn new(page: Option<i64>, page_size: Option<i64>) -> Self {
        Self {
            page: page.unwrap_or(DEFAULT_PAGE).max(1),
            page_size: page_size
                .unwrap_or(DEFAULT_PAGE_SIZE)
                .clamp(1, MAX_PAGE_SIZE),
        }
    }

    /// 页码。
    pub fn page(&self) -> i64 {
        self.page
    }

    /// 每页数量。
    pub fn page_size(&self) -> i64 {
        self.page_size
    }

    /// SQL 偏移量；页码极大时饱和，避免整数溢出。
    pub fn offset(&self) -> i64 {
        (self.page - 1).saturating_mul(self.page_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_defaults_and_bounds() {
        let default = PageParams::new(None, None);
        assert_eq!(
            (default.page(), default.page_size()),
            (1, DEFAULT_PAGE_SIZE)
        );

        let clamped = PageParams::new(Some(0), Some(0));
        assert_eq!((clamped.page(), clamped.page_size()), (1, 1));

        let bounded = PageParams::new(Some(-5), Some(MAX_PAGE_SIZE + 1));
        assert_eq!((bounded.page(), bounded.page_size()), (1, MAX_PAGE_SIZE));
    }

    #[test]
    fn computes_offset_and_saturates() {
        assert_eq!(PageParams::new(Some(3), Some(20)).offset(), 40);
        assert_eq!(
            PageParams::new(Some(i64::MAX), Some(MAX_PAGE_SIZE)).offset(),
            i64::MAX
        );
    }
}
