use serde::Serialize;

#[derive(Clone, Copy)]
pub struct Schedule {
    pub run: i64,
    pub slot: i64,
}

pub struct Candidate {
    pub id: String,
    pub handle: String,
    pub url: String,
    pub title: String,
    pub published: Option<i64>,
    pub last_slot: Option<i64>,
}

#[derive(Clone, Serialize)]
pub struct Failure {
    pub id: String,
    pub title: String,
    pub at: i64,
    pub message: String,
}

#[derive(Clone, Default, Serialize)]
pub struct Review {
    pub planned: usize,
    pub success: usize,
    pub skipped: usize,
    pub failures: Vec<Failure>,
}

#[derive(Serialize)]
pub struct Observation {
    pub at: i64,
    pub values: [Option<String>; 5],
}

#[derive(Serialize)]
pub struct History {
    pub rows: Vec<Observation>,
    pub latest: [Option<(String, i64)>; 5],
}
