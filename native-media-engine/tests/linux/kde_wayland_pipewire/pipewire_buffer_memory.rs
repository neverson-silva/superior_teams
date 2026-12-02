#![cfg(target_os = "linux")]

use pipewire::spa::buffer::DataType;
use superiorteams_media_platform::{
    PipeWireBufferDataCounts, PipeWireMemoryType, classify_pipewire_memory_type,
};

#[test]
fn pipewire_data_types_are_classified_without_mapping_payload_memory() {
    assert_eq!(
        classify_pipewire_memory_type(DataType::Invalid),
        PipeWireMemoryType::Invalid
    );
    assert_eq!(
        classify_pipewire_memory_type(DataType::MemPtr),
        PipeWireMemoryType::MemPtr
    );
    assert_eq!(
        classify_pipewire_memory_type(DataType::MemFd),
        PipeWireMemoryType::MemFd
    );
    assert_eq!(
        classify_pipewire_memory_type(DataType::DmaBuf),
        PipeWireMemoryType::DmaBuf
    );
    assert_eq!(
        classify_pipewire_memory_type(DataType::MemId),
        PipeWireMemoryType::MemId
    );
}

#[test]
fn buffer_data_metrics_count_each_storage_block_and_preserve_unknown_type() {
    let mut counts = PipeWireBufferDataCounts::default();
    for data_type in [
        DataType::MemPtr,
        DataType::MemPtr,
        DataType::MemFd,
        DataType::DmaBuf,
        DataType::MemId,
        DataType::Invalid,
        DataType::from_raw(99),
    ] {
        counts.record(data_type);
    }

    assert_eq!(counts.mem_ptr, 2);
    assert_eq!(counts.mem_fd, 1);
    assert_eq!(counts.dma_buf, 1);
    assert_eq!(counts.mem_id, 1);
    assert_eq!(counts.invalid, 1);
    assert_eq!(counts.unknown, 1);
    assert_eq!(counts.first_unknown_raw_type, Some(99));
}
