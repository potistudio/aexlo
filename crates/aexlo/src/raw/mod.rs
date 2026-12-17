pub(crate) mod ansi;
pub(crate) mod interact;

#[repr(transparent)]
pub(crate) struct StaticTable<T>(T);

// SAFETY: 格納する T は不変の C 関数ポインタテーブル（および NULL 予約枠）のみであり、
// 初期化後に一切書き換えられないため、スレッド間共有は健全。
unsafe impl<T> Sync for StaticTable<T> {}

impl<T> StaticTable<T> {
	pub const fn new(inner: T) -> Self {
		Self(inner)
	}

	pub const fn get(&'static self) -> &'static T {
		&self.0
	}

	pub fn as_mut_ptr(&'static self) -> *mut T {
		(&raw const self.0).cast_mut()
	}
}
