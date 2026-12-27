use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
    io,
};

const PAGE_SIZE: usize = 100;

#[derive(PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
}

impl Ord for FileEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // 1) Directories first
        let directory_order = other.is_dir.cmp(&self.is_dir);
        // 2) then naturally by filename
        directory_order
            .then_with(|| natord::compare_ignore_case(&self.name, &other.name))
            .then_with(|| self.name.cmp(&other.name))
    }
}

impl PartialOrd for FileEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy)]
pub enum PagePosition<'a> {
    First,
    Last,
    Before(&'a FilePage),
    After(&'a FilePage),
    Containing(&'a FileEntry),
}

#[derive(Default)]
pub struct FilePage {
    pub entries: Vec<FileEntry>,
    pub index: usize,
    pub count: usize,
}

impl FilePage {
    pub fn load<I: Iterator<Item = FileEntry>>(
        position: PagePosition,
        list_files: impl Fn() -> io::Result<I>,
    ) -> io::Result<FilePage> {
        let mut total = 0usize;
        let files = list_files()?.inspect(|_| total += 1);

        let (index, entries) = match position {
            PagePosition::First => (0, smallest(files, PAGE_SIZE)),
            PagePosition::Last => {
                let mut entries = largest(files, PAGE_SIZE);
                let index = total.saturating_sub(1) / PAGE_SIZE;
                entries.drain(..entries.len() - (total - index * PAGE_SIZE));
                (index, entries)
            }
            PagePosition::Before(page) => {
                let files = files.filter(|file| Some(file) < page.entries.first());
                (page.index - 1, largest(files, PAGE_SIZE))
            }
            PagePosition::After(page) => {
                let files = files.filter(|file| Some(file) > page.entries.last());
                (page.index + 1, smallest(files, PAGE_SIZE))
            }
            PagePosition::Containing(entry) => {
                let mut rank = 0;
                let before = files.filter(|file| file < entry).inspect(|_| rank += 1);
                let mut entries = largest(before, PAGE_SIZE);
                entries.drain(..entries.len() - rank % PAGE_SIZE);

                let after = list_files()?.filter(|file| file >= entry);
                entries.extend(smallest(after, PAGE_SIZE - entries.len()));
                (rank / PAGE_SIZE, entries)
            }
        };

        if entries.is_empty() && !matches!(position, PagePosition::First) {
            return Self::load(PagePosition::First, list_files);
        }

        Ok(FilePage {
            entries,
            index,
            count: total.div_ceil(PAGE_SIZE).max(1),
        })
    }
}

fn smallest<T: Ord>(items: impl Iterator<Item = T>, count: usize) -> Vec<T> {
    let mut heap = BinaryHeap::with_capacity(count + 1);
    for item in items {
        heap.push(item);
        if heap.len() > count {
            heap.pop();
        }
    }
    heap.into_sorted_vec()
}

fn largest<T: Ord>(items: impl Iterator<Item = T>, count: usize) -> Vec<T> {
    let items = smallest(items.map(Reverse), count);
    items.into_iter().rev().map(|Reverse(item)| item).collect()
}
