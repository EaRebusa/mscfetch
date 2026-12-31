export class Track {
  constructor({ id, title, channel, duration, url, thumbnail }) {
    this.id = id;
    this.title = title || 'Unknown Title';
    this.channel = channel || 'Unknown Channel';
    this.duration = duration ?? 0;
    this.url = url;
    this.thumbnail = thumbnail || null;
  }

  getFormattedDuration() {
    if (this.duration === null || this.duration === undefined || this.duration === '' || this.duration === 'N/A') {
      return 'Unknown';
    }
    let numericDuration = this.duration;
    if (typeof numericDuration === 'string') {
      if (numericDuration.includes(':')) return numericDuration;
      numericDuration = Number(numericDuration);
    }
    if (typeof numericDuration !== 'number' || Number.isNaN(numericDuration) || numericDuration <= 0) {
      return 'Unknown';
    }
    const totalSeconds = Math.floor(numericDuration);
    const hours = Math.floor(totalSeconds / 3600);
    const minutes = Math.floor((totalSeconds % 3600) / 60);
    const seconds = totalSeconds % 60;
    if (hours > 0) {
      return `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
    }
    return `${minutes}:${seconds.toString().padStart(2, '0')}`;
  }
}
