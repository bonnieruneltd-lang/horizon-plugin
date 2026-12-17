use horizon_core::RegionId;
use horizon_persistence::{read_if_exists, RegionStore, StoreError, MAX_REGION_FILE_BYTES};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static TRACK_ALLOCATIONS: AtomicBool = AtomicBool::new(false);
static REJECT_LARGE_ALLOCATIONS: AtomicBool = AtomicBool::new(false);
static LARGEST_ALLOCATION: AtomicUsize = AtomicUsize::new(0);
const TEST_ALLOCATION_LIMIT: usize = 1024 * 1024;

struct TrackingAllocator;

// SAFETY: Every allocation is delegated to `System` with the original layout,
// except deliberately rejected large requests while this isolated test is armed.
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if reject_allocation(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: `layout` is passed unchanged to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if reject_allocation(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: `layout` is passed unchanged to the system allocator.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The pointer was allocated by `System` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if reject_allocation(new_size) {
            return std::ptr::null_mut();
        }
        // SAFETY: The pointer and old layout came from `System`; `new_size`
        // matches the caller's requested new layout.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

fn record_allocation(size: usize) {
    if TRACK_ALLOCATIONS.load(Ordering::Relaxed) {
        LARGEST_ALLOCATION.fetch_max(size, Ordering::Relaxed);
    }
}

fn reject_allocation(size: usize) -> bool {
    record_allocation(size);
    REJECT_LARGE_ALLOCATIONS.load(Ordering::Relaxed) && size >= TEST_ALLOCATION_LIMIT
}

#[test]
fn region_load_is_bounded_and_read_if_exists_refuses_before_large_allocation() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let region_path = store.path(RegionId(0));
    let file = std::fs::File::create(&region_path).unwrap();
    file.set_len(MAX_REGION_FILE_BYTES + 1).unwrap();
    drop(file);

    LARGEST_ALLOCATION.store(0, Ordering::Relaxed);
    TRACK_ALLOCATIONS.store(true, Ordering::SeqCst);
    let region_result = store.load_payload(RegionId(0));
    TRACK_ALLOCATIONS.store(false, Ordering::SeqCst);
    assert!(matches!(
        region_result,
        Err(StoreError::OversizedRegionFile {
            size,
            maximum,
            ..
        }) if size == MAX_REGION_FILE_BYTES + 1 && maximum == MAX_REGION_FILE_BYTES
    ));
    let region_largest = LARGEST_ALLOCATION.load(Ordering::Relaxed);
    println!("largest_allocation_during_region_refusal={region_largest}");
    assert!(
        region_largest < TEST_ALLOCATION_LIMIT,
        "region refusal attempted a {region_largest}-byte allocation"
    );

    let helper_path = dir.path().join("oversized.json");
    let file = std::fs::File::create(&helper_path).unwrap();
    file.set_len(MAX_REGION_FILE_BYTES + 1).unwrap();
    drop(file);

    LARGEST_ALLOCATION.store(0, Ordering::Relaxed);
    REJECT_LARGE_ALLOCATIONS.store(true, Ordering::SeqCst);
    TRACK_ALLOCATIONS.store(true, Ordering::SeqCst);
    let helper_result = read_if_exists(&helper_path);
    TRACK_ALLOCATIONS.store(false, Ordering::SeqCst);
    REJECT_LARGE_ALLOCATIONS.store(false, Ordering::SeqCst);

    let error = helper_result.expect_err("oversized sparse file must be refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let message = error.to_string();
    assert!(
        message.contains(&helper_path.display().to_string())
            && message.contains(&(MAX_REGION_FILE_BYTES + 1).to_string())
            && message.contains(&MAX_REGION_FILE_BYTES.to_string()),
        "error must name path, observed size and limit: {message}"
    );
    println!("read_if_exists_error={message}");

    let helper_largest = LARGEST_ALLOCATION.load(Ordering::Relaxed);
    println!("largest_allocation_during_read_if_exists_refusal={helper_largest}");
    assert!(
        helper_largest < TEST_ALLOCATION_LIMIT,
        "read_if_exists attempted a {helper_largest}-byte allocation"
    );
}
