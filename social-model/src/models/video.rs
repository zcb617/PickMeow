use chrono::NaiveDate;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Window {
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
}

impl Window {
    pub fn contains(self, date: NaiveDate) -> bool {
        (self.from_date..=self.to_date).contains(&date)
    }
}
