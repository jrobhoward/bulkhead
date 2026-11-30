#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use rstest::rstest;

use super::*;

const MIB: u64 = 1 << 20;

#[rstest]
#[case::no_length(None, 64 * MIB, true, Plan::Memory(16 * MIB))]
#[case::small(Some(MIB), 64 * MIB, false, Plan::Memory(16 * MIB))]
#[case::cap_under_a_frame(Some(MIB), 2 * MIB, false, Plan::Memory(2 * MIB))]
#[case::over_a_frame_with_blobs(Some(40 * MIB), 64 * MIB, true, Plan::Blob(40 * MIB))]
fn plan____length_cap_and_blobs____read_in_memory_or_a_blob(
    #[case] declared: Option<u64>,
    #[case] max_body: u64,
    #[case] blobs: bool,
    #[case] want: Plan,
) {
    let got = plan(declared, max_body, blobs);

    assert_eq!(got, want);
}

#[rstest]
#[case::over_the_cap(Some(65 * MIB), 64 * MIB, true, "over 67108864 bytes")]
#[case::over_a_frame_without_blobs(Some(40 * MIB), 64 * MIB, false, "needs bulkhead:blobs")]
fn plan____over_the_cap_or_a_frame_without_blobs____refused(
    #[case] declared: Option<u64>,
    #[case] max_body: u64,
    #[case] blobs: bool,
    #[case] why: &str,
) {
    let got = plan(declared, max_body, blobs);

    assert!(
        matches!(&got, Plan::Refuse(HttpError::Other(e)) if e.contains(why)),
        "{got:?}"
    );
}
