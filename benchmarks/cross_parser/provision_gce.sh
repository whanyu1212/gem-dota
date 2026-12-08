#!/usr/bin/env bash
set -euo pipefail

# Provision or delete an ephemeral GCE benchmark VM in the same region as the GCS corpus bucket.
#
# Usage:
#   ./provision_gce.sh create
#   ./provision_gce.sh ssh
#   ./provision_gce.sh delete

ACTION="${1:-create}"
VM_NAME="${GCE_VM_NAME:-gem-bench-c3}"
ZONE="${GCE_ZONE:-us-central1-a}"
MACHINE_TYPE="${GCE_MACHINE_TYPE:-c3-standard-8}"
BOOT_DISK_SIZE="${GCE_DISK_SIZE:-80GB}"
IMAGE_FAMILY="ubuntu-2404-lts-amd64"
IMAGE_PROJECT="ubuntu-os-cloud"

case "${ACTION}" in
  create)
    echo "Creating GCE VM ${VM_NAME} (${MACHINE_TYPE}) in ${ZONE}..."
    gcloud compute instances create "${VM_NAME}" \
      --zone="${ZONE}" \
      --machine-type="${MACHINE_TYPE}" \
      --image-family="${IMAGE_FAMILY}" \
      --image-project="${IMAGE_PROJECT}" \
      --boot-disk-size="${BOOT_DISK_SIZE}" \
      --boot-disk-type="pd-ssd" \
      --boot-disk-auto-delete \
      --scopes="https://www.googleapis.com/auth/devstorage.read_write" \
      --metadata="startup-script=#!/bin/bash
mkdir -p /mnt/bench && chmod 777 /mnt/bench
shutdown -h +240 'gem cross-parser benchmark safety auto-shutdown' || true"
    echo ""
    echo "VM ready. Safety auto-shutdown scheduled for +240 minutes."
    echo "Connect with: gcloud compute ssh ${VM_NAME} --zone=${ZONE}"
    ;;
  ssh)
    exec gcloud compute ssh "${VM_NAME}" --zone="${ZONE}" -- "${@:2}"
    ;;
  delete)
    echo "Deleting GCE VM ${VM_NAME} in ${ZONE}..."
    gcloud compute instances delete "${VM_NAME}" --zone="${ZONE}" --quiet
    ;;
  *)
    echo "Usage: $0 {create|ssh|delete}" >&2
    exit 2
    ;;
esac
